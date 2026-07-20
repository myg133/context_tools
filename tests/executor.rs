//! Integration tests for the executor layer.
//!
//! Covers:
//! - `MockExecutor` — canned responses + unknown-tool failure shape
//! - `HttpExecutor::build_request` — URL building, query strings,
//!   POST bodies, auth headers, unknown-tool errors
//! - `ToolResult` constructors
//! - End-to-end: assembled trace + tool invocation round-trip

use context_tools::executor::{
    HttpExecutor, HttpRequest, MockExecutor, ToolExecutor, ToolInvocation, ToolResult,
};
use context_tools::types::ToolSpec;

#[tokio::test]
async fn mock_executor_returns_canned_response_for_known_tool() {
    let exec = MockExecutor::new().with_response("weather-api", r#"{"temp":25}"#);
    let inv = ToolInvocation::new("weather-api", serde_json::json!({"city": "Shanghai"}));
    let r = exec.execute(&inv).await.unwrap();
    assert!(r.success);
    assert_eq!(r.tool_name, "weather-api");
    assert_eq!(r.content, r#"{"temp":25}"#);
    assert!(r.error.is_none());
}

#[tokio::test]
async fn mock_executor_reports_failure_for_unknown_tool() {
    let exec = MockExecutor::new();
    let inv = ToolInvocation::new("ghost", serde_json::json!({}));
    let r = exec.execute(&inv).await.unwrap();
    assert!(!r.success);
    assert!(r.content.is_empty());
    let err = r.error.as_deref().unwrap();
    assert!(err.contains("no mock response"), "got: {}", err);
    assert!(err.contains("ghost"));
}

#[tokio::test]
async fn mock_executor_can_register_in_place() {
    let mut exec = MockExecutor::new();
    exec.register("a", "AAA");
    let r = exec
        .execute(&ToolInvocation::new("a", serde_json::json!({})))
        .await
        .unwrap();
    assert_eq!(r.content, "AAA");
}

#[test]
fn http_executor_builds_get_with_query_string() {
    let exec = HttpExecutor::new(vec![spec("weather-api", "GET", Some("https://api.x/y"), None)]);
    let inv = ToolInvocation::new(
        "weather-api",
        serde_json::json!({"city": "Shanghai", "units": "metric"}),
    );
    let req = exec.build_request(&inv).unwrap();
    assert_eq!(req.method, "GET");
    assert_eq!(req.url, "https://api.x/y?city=Shanghai&units=metric");
    assert!(req.body.is_none());
    // No auth header.
    assert!(!req.headers.iter().any(|(k, _)| k == "Authorization"));
}

#[test]
fn http_executor_builds_post_with_json_body_and_content_type() {
    let exec = HttpExecutor::new(vec![spec("search", "POST", Some("https://api.x/q"), None)]);
    let inv = ToolInvocation::new(
        "search",
        serde_json::json!({"q": "rust", "limit": 5}),
    );
    let req = exec.build_request(&inv).unwrap();
    assert_eq!(req.method, "POST");
    assert_eq!(req.url, "https://api.x/q");
    let body = req.body.expect("body present");
    assert!(body.contains("\"q\":\"rust\""));
    assert!(body.contains("\"limit\":5"));
    assert!(req
        .headers
        .iter()
        .any(|(k, v)| k == "Content-Type" && v == "application/json"));
}

#[test]
fn http_executor_includes_auth_header_from_env() {
    std::env::set_var("WEATHER_API_API_KEY", "secret-xyz");
    let exec = HttpExecutor::new(vec![spec(
        "weather-api",
        "GET",
        Some("https://api.x/y"),
        Some("api_key"),
    )]);
    let req = exec
        .build_request(&ToolInvocation::new("weather-api", serde_json::json!({})))
        .unwrap();
    let auth = req
        .headers
        .iter()
        .find(|(k, _)| k == "Authorization")
        .expect("auth header present");
    assert_eq!(auth.1, "Bearer secret-xyz");
    std::env::remove_var("WEATHER_API_API_KEY");
}

#[test]
fn http_executor_unknown_tool_errors_clearly() {
    let exec = HttpExecutor::new(vec![spec("a", "GET", Some("https://a"), None)]);
    let err = exec
        .build_request(&ToolInvocation::new("ghost", serde_json::json!({})))
        .unwrap_err()
        .to_string();
    assert!(err.contains("unknown tool"));
    assert!(err.contains("ghost"));
}

#[test]
fn http_executor_inline_tool_errors_at_build_time() {
    let exec = HttpExecutor::new(vec![spec("calc", "INLINE", None, None)]);
    let err = exec
        .build_request(&ToolInvocation::new(
            "calc",
            serde_json::json!({"expr": "1+1"}),
        ))
        .unwrap_err()
        .to_string();
    assert!(err.contains("INLINE"));
}

#[test]
fn http_executor_execute_is_stubbed_until_d_iteration() {
    // Removed in D iteration — execute now actually fires HTTP.
    // The async + network-dependent behavior is covered indirectly
    // by the tool-loop integration tests in tests/loop.rs.
}

#[test]
fn http_request_to_curl_is_valid_one_liner() {
    let req = HttpRequest {
        method: "POST".to_string(),
        url: "https://api.x/y".to_string(),
        headers: vec![
            ("Authorization".to_string(), "Bearer secret".to_string()),
            ("Content-Type".to_string(), "application/json".to_string()),
        ],
        body: Some(r#"{"q":"rust"}"#.to_string()),
    };
    let curl = req.to_curl();
    assert!(curl.starts_with("curl -X POST"));
    assert!(curl.contains("-H 'Authorization: Bearer secret'"));
    assert!(curl.contains("-H 'Content-Type: application/json'"));
    assert!(curl.contains(r#"--data-raw '{"q":"rust"}'"#));
    assert!(curl.ends_with("'https://api.x/y'"));
}

#[test]
fn tool_result_success_and_failure_constructors() {
    let ok = ToolResult::success("a", "AAA", 12);
    assert!(ok.success);
    assert_eq!(ok.tool_name, "a");
    assert_eq!(ok.content, "AAA");
    assert_eq!(ok.latency_ms, 12);
    assert!(ok.error.is_none());

    let err = ToolResult::failure("b", "boom", 3);
    assert!(!err.success);
    assert!(err.content.is_empty());
    assert_eq!(err.error.as_deref(), Some("boom"));
    assert_eq!(err.latency_ms, 3);
}

#[tokio::test]
async fn end_to_end_assembled_then_tool_loop_with_mock() {
    // Demonstrates the call shape that the future tool loop will use:
    // 1. The LLM emits tool_calls.
    // 2. For each call, build a ToolInvocation.
    // 3. Run it via the executor.
    // 4. The results feed back into the assembler for the next step.
    let exec = MockExecutor::new()
        .with_response("weather-api", r#"{"temp":25,"condition":"sunny"}"#)
        .with_response("search-web", "Top hit: ...");

    // Simulate two tool_calls from the model.
    let calls = vec![
        ("weather-api", serde_json::json!({"city": "Shanghai"})),
        ("search-web", serde_json::json!({"q": "weather Shanghai"})),
    ];

    let mut outputs = std::collections::HashMap::new();
    for (name, args) in &calls {
        let inv = ToolInvocation::new(*name, args.clone());
        let r = exec.execute(&inv).await.unwrap();
        assert!(r.success, "tool {} failed: {:?}", name, r.error);
        outputs.insert(name.to_string(), r.content);
    }

    assert_eq!(outputs.get("weather-api").unwrap(), r#"{"temp":25,"condition":"sunny"}"#);
    assert_eq!(outputs.get("search-web").unwrap(), "Top hit: ...");
}

// ----------------------------------------------------------------------------
// Helpers
// ----------------------------------------------------------------------------

fn spec(name: &str, method: &str, url: Option<&str>, auth: Option<&str>) -> ToolSpec {
    ToolSpec {
        name: name.to_string(),
        method: method.to_string(),
        url: url.map(|s| s.to_string()),
        auth: auth.map(|s| s.to_string()),
        params: None,
        output: None,
    }
}