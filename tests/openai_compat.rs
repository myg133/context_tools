//! Tests for the OpenAI-compatible adapter.
//!
//! Covers:
//! - Parsing canned OpenAI responses (tool-call + plain-text shapes).
//! - Building an OpenAI request from a `Design` + assembled trace.
//! - Translating assembled slots to a `Vec<Message>`.
//! - Translating a `tools` slot to the OpenAI `Tool[]` shape.
//!
//! No network calls — request/response shape correctness only. The
//! reqwest wiring lands alongside the tool executor.

use context_tools::llm::openai_compat::{
    messages_from_assembled, split_history_into_messages, tools_from_slot,
};
use context_tools::llm::types::{ChatRequest, Message, Role};
use context_tools::llm::{ChatResponse, LlmAdapter, OpenAiAdapter, ToolCall};
use context_tools::trace::{AssembledSlot, SlotSource};
use context_tools::types::{
    Design, Position, Slot, SlotKind, Strategy, ToolSpec,
};

fn make_assembled(id: &str, kind: SlotKind, content: &str, position_index: usize) -> AssembledSlot {
    AssembledSlot {
        id: id.to_string(),
        kind,
        position_index,
        content: content.to_string(),
        token_estimate: content.chars().count() / 3,
        budget: 1000,
        strategy_applied: None,
        source: SlotSource::Static,
        notes: vec![],
    }
}

#[test]
fn parses_tool_call_response() {
    let json = include_str!("../examples/canned-openai-tool-call-response.json");
    let resp: ChatResponse = serde_json::from_str(json).expect("parse tool-call response");

    assert_eq!(resp.id, "chatcmpl-test-abc123");
    assert_eq!(resp.choices.len(), 1);
    assert_eq!(resp.choices[0].finish_reason.as_deref(), Some("tool_calls"));

    let calls = resp.first_tool_calls().expect("tool_calls present");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].id, "call_abc123");
    assert_eq!(calls[0].function.name, "weather-api");
    assert_eq!(calls[0].function.arguments, "{\"city\":\"Shanghai\",\"units\":\"metric\"}");

    let usage = resp.usage.as_ref().expect("usage present");
    assert_eq!(usage.total_tokens, 1315);
    assert_eq!(usage.prompt_tokens, 1280);
    assert_eq!(usage.completion_tokens, 35);
}

#[test]
fn parses_plain_text_response() {
    let json = include_str!("../examples/canned-openai-plain-response.json");
    let resp: ChatResponse = serde_json::from_str(json).expect("parse plain response");

    assert_eq!(
        resp.first_content(),
        Some("上海今天天气晴朗，气温 25°C，适合户外活动。")
    );
    assert!(resp.first_tool_calls().is_none());
    assert_eq!(resp.choices[0].finish_reason.as_deref(), Some("stop"));
}

#[test]
fn messages_from_assembled_orders_system_first_then_user() {
    let slots = vec![
        make_assembled("system", SlotKind::Rules, "You are helpful.", 0),
        make_assembled("skills", SlotKind::Skills, "Be concise.", 1),
        make_assembled("history", SlotKind::History, "", 2),
        make_assembled("u", SlotKind::User, "Hello", 3),
    ];
    let msgs = messages_from_assembled(&slots);
    assert_eq!(msgs.len(), 2, "system + user (history empty)");

    assert_eq!(msgs[0].role, Role::System);
    let sys_content = msgs[0].content.as_deref().unwrap();
    assert!(sys_content.contains("You are helpful."));
    assert!(sys_content.contains("Be concise."));

    assert_eq!(msgs[1].role, Role::User);
    assert_eq!(msgs[1].content.as_deref(), Some("Hello"));
}

#[test]
fn messages_from_assembled_skips_tools_and_empty_httpapi() {
    let slots = vec![
        make_assembled("sys", SlotKind::Rules, "x", 0),
        // tools slot — should NOT appear as a message
        AssembledSlot {
            id: "tools".into(),
            kind: SlotKind::Tools,
            position_index: 1,
            content: "[GET] foo".into(),
            token_estimate: 3,
            budget: 100,
            strategy_applied: None,
            source: SlotSource::Static,
            notes: vec![],
        },
        // empty http-api — should NOT appear as a message
        AssembledSlot {
            id: "live".into(),
            kind: SlotKind::HttpApi,
            position_index: 2,
            content: "".into(),
            token_estimate: 0,
            budget: 100,
            strategy_applied: None,
            source: SlotSource::Static,
            notes: vec![],
        },
        make_assembled("u", SlotKind::User, "hi", 3),
    ];
    let msgs = messages_from_assembled(&slots);
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0].role, Role::System);
    assert_eq!(msgs[1].role, Role::User);
}

#[test]
fn history_split_round_trips_user_assistant_pairs() {
    let history = "user: 上海天气怎么样？\nassistant: 今天晴，25°C。\n\nuser: 明天呢？\nassistant: 多云，18°C。";
    let msgs = split_history_into_messages(history);
    assert_eq!(msgs.len(), 4);
    assert_eq!(msgs[0].role, Role::User);
    assert_eq!(msgs[0].content.as_deref(), Some("上海天气怎么样？"));
    assert_eq!(msgs[1].role, Role::Assistant);
    assert_eq!(msgs[1].content.as_deref(), Some("今天晴，25°C。"));
    assert_eq!(msgs[2].role, Role::User);
    assert_eq!(msgs[2].content.as_deref(), Some("明天呢？"));
    assert_eq!(msgs[3].role, Role::Assistant);
    assert_eq!(msgs[3].content.as_deref(), Some("多云，18°C。"));
}

#[test]
fn tools_from_slot_translates_specs_to_openai_functions() {
    let slot = Slot {
        id: "functions".into(),
        kind: SlotKind::Tools,
        budget: 2000,
        strategy: None,
        position: Position::After,
        tools: vec![
            ToolSpec {
                name: "weather-api".into(),
                method: "GET".into(),
                url: Some("https://api.weather.com/v1/current".into()),
                auth: Some("api_key".into()),
                params: Some(serde_json::json!({
                    "type": "object",
                    "properties": {
                        "city": {"type": "string"}
                    }
                })),
                output: Some("live-data[weather-result]".into()),
            },
            ToolSpec {
                name: "calc".into(),
                method: "INLINE".into(),
                url: None,
                auth: None,
                params: None,
                output: None,
            },
        ],
        content: None,
        writing_tools: vec![],
        timeout: None,
        retry: None,
    };

    let tools = tools_from_slot(&slot);
    assert_eq!(tools.len(), 2);

    assert_eq!(tools[0].kind, "function");
    assert_eq!(tools[0].function.name, "weather-api");
    assert_eq!(
        tools[0].function.description.as_deref(),
        Some("GET https://api.weather.com/v1/current")
    );
    assert!(tools[0].function.parameters.is_some());

    // calc: no URL → description substitutes "inline"
    assert_eq!(tools[1].function.description.as_deref(), Some("INLINE inline"));
    // params missing → empty object schema
    assert_eq!(
        tools[1].function.parameters.as_ref().unwrap(),
        &serde_json::json!({"type": "object", "properties": {}})
    );
}

#[test]
fn chat_request_serializes_to_openai_shape() {
    let req = ChatRequest::new(
        "gpt-4o",
        vec![
            Message {
                role: Role::System,
                content: Some("You are helpful.".into()),
                tool_call_id: None,
                tool_calls: None,
            },
            Message {
                role: Role::User,
                content: Some("What's the weather?".into()),
                tool_call_id: None,
                tool_calls: None,
            },
        ],
    )
    .with_tools(vec![]);

    let json = serde_json::to_value(&req).unwrap();
    assert_eq!(json["model"], "gpt-4o");
    assert_eq!(json["messages"][0]["role"], "system");
    assert_eq!(json["messages"][0]["content"], "You are helpful.");
    assert_eq!(json["messages"][1]["role"], "user");
    assert_eq!(json["tool_choice"], "auto");
    // Empty tools array still present (we attached it explicitly).
    assert!(json["tools"].is_array());
}

#[test]
fn chat_request_omits_none_fields() {
    let req = ChatRequest::new("gpt-4o", vec![]);
    let json = serde_json::to_value(&req).unwrap();
    assert_eq!(json["model"], "gpt-4o");
    assert_eq!(json["messages"].as_array().unwrap().len(), 0);
    // None fields must NOT appear in serialized JSON.
    assert!(json.get("tools").is_none());
    assert!(json.get("tool_choice").is_none());
    assert!(json.get("temperature").is_none());
    assert!(json.get("max_tokens").is_none());
}

#[test]
fn openai_adapter_provider_name() {
    let a = OpenAiAdapter::new("https://api.openai.com/v1", Some("sk-test".into()));
    assert_eq!(a.provider_name(), "openai-compat");
}

#[tokio::test]
async fn openai_adapter_chat_actually_wires_now() {
    // Now that chat is wired to reqwest, point at an unreachable host
    // and confirm we get a transport error (not the "not wired" bail).
    let a = OpenAiAdapter::new("http://127.0.0.1:1", None) // port 1: nothing listens
        .with_timeout(std::time::Duration::from_millis(500));
    let req = ChatRequest::new("gpt-4o", vec![]);
    let err = a.chat(&req).await.unwrap_err().to_string();
    assert!(
        !err.contains("not yet wired"),
        "chat should no longer be stubbed: {}",
        err
    );
}

#[test]
fn tool_call_serde_round_trip() {
    let call = ToolCall {
        id: "call_xyz".into(),
        kind: "function".into(),
        function: context_tools::llm::ToolCallFunction {
            name: "search".into(),
            arguments: "{\"q\":\"rust\"}".into(),
        },
    };
    let json = serde_json::to_string(&call).unwrap();
    let back: ToolCall = serde_json::from_str(&json).unwrap();
    assert_eq!(back.id, "call_xyz");
    assert_eq!(back.kind, "function");
    assert_eq!(back.function.name, "search");
}

#[test]
fn design_with_tool_spec_round_trip_via_assembled() {
    // End-to-end shape: design → assemble → messages → ChatRequest → JSON.
    let design = Design {
        name: "weather-agent".into(),
        model: "gpt-4o".into(),
        context_window: 200_000,
        slots: vec![
            Slot {
                id: "system".into(),
                kind: SlotKind::Rules,
                budget: 1000,
                strategy: None,
                position: Position::Anchor,
                tools: vec![],
                content: Some("You are a weather assistant.".into()),
                writing_tools: vec![],
                timeout: None,
                retry: None,
            },
            Slot {
                id: "functions".into(),
                kind: SlotKind::Tools,
                budget: 2000,
                strategy: None,
                position: Position::After,
                tools: vec![ToolSpec {
                    name: "weather-api".into(),
                    method: "GET".into(),
                    url: Some("https://api.weather.com".into()),
                    auth: None,
                    params: None,
                    output: None,
                }],
                content: None,
                writing_tools: vec![],
                timeout: None,
                retry: None,
            },
            Slot {
                id: "u".into(),
                kind: SlotKind::User,
                budget: 200,
                strategy: None,
                position: Position::Last,
                tools: vec![],
                content: None,
                writing_tools: vec![],
                timeout: None,
                retry: None,
            },
        ],
    };

    use context_tools::assembler::{assemble, CharEstimator};
    let trace = assemble(&design, &[], "上海天气", &std::collections::HashMap::new(), &CharEstimator);
    let messages = messages_from_assembled(&trace.slots);

    let tools_slot = design.slots.iter().find(|s| s.id == "functions").unwrap();
    let tools = tools_from_slot(tools_slot);

    let req = ChatRequest::new(&design.model, messages).with_tools(tools);
    let json = serde_json::to_string_pretty(&req).unwrap();

    // Sanity-check the wire shape: model, system message, user message, tools.
    assert!(json.contains("\"model\": \"gpt-4o\""));
    assert!(json.contains("\"role\": \"system\""));
    assert!(json.contains("\"role\": \"user\""));
    assert!(json.contains("\"name\": \"weather-api\""));
    assert!(json.contains("\"type\": \"function\""));
    assert!(json.contains("\"tool_choice\": \"auto\""));
}

// Silence unused-import warning if Strategy isn't used elsewhere.
#[allow(dead_code)]
fn _strategy_marker() -> Strategy {
    Strategy::Fixed { elasticity: 5 }
}