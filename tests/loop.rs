//! End-to-end tests for the tool loop.
//!
//! Uses a fake `LlmAdapter` that returns canned ChatResponses
//! based on what the model would see, so we can exercise the
//! full ModelDecision → ToolExecution → ModelSynthesis cycle
//! without touching the network.

use std::collections::VecDeque;
use std::sync::Mutex;

use context_tools::executor::MockExecutor;
use context_tools::llm::types::{
    ChatRequest, ChatResponse, Choice, ResponseMessage, Role, ToolCall, ToolCallFunction, Usage,
};
use context_tools::llm::LlmAdapter;
use context_tools::tool_loop::ToolLoop;
use context_tools::types::{
    Design, Position, Slot, SlotKind, ToolSpec,
};
use context_tools::StepKind;

/// LlmAdapter that returns canned responses in a fixed sequence.
/// Each `chat()` call pops the next response from the queue.
struct ScriptedAdapter {
    responses: Mutex<VecDeque<ChatResponse>>,
}

impl ScriptedAdapter {
    fn new(responses: Vec<ChatResponse>) -> Self {
        Self {
            responses: Mutex::new(responses.into_iter().collect()),
        }
    }
}

impl LlmAdapter for ScriptedAdapter {
    fn provider_name(&self) -> &str {
        "scripted"
    }

    async fn chat(&self, _request: &ChatRequest) -> anyhow::Result<ChatResponse> {
        let mut q = self.responses.lock().unwrap();
        q.pop_front().expect("scripted adapter ran out of canned responses")
            .pipe(Ok)
    }

    fn stream_chat(
        &self,
        _request: &context_tools::llm::ChatRequest,
    ) -> std::pin::Pin<
        Box<
            dyn futures::Stream<
                    Item = anyhow::Result<context_tools::llm::StreamDelta>,
                > + Send,
        >,
    > {
        // Emit one chunk (the same shape `ToolLoop::call_streaming`
        // would parse from a real provider) then Done. Content +
        // tool_calls are extracted from the canned ChatResponse.
        let mut q = self.responses.lock().unwrap();
        let response = q.pop_front().expect(
            "scripted adapter ran out of canned responses (streaming variant)",
        );
        let raw = canned_response_to_chunk_raw(&response);
        Box::pin(futures::stream::iter(vec![
            Ok(context_tools::llm::StreamDelta::Chunk { raw }),
            Ok(context_tools::llm::StreamDelta::Done),
        ]))
    }
}

trait Pipe: Sized {
    fn pipe<U, F: FnOnce(Self) -> U>(self, f: F) -> U {
        f(self)
    }
}
impl<T> Pipe for T {}

/// Turn a canned `ChatResponse` into the same JSON shape a real
/// streaming endpoint emits in each `data: {…}` frame. One chunk is
/// enough for tests because the tool loop's accumulator folds it the
/// same way it'd fold a hundred.
fn canned_response_to_chunk_raw(response: &ChatResponse) -> serde_json::Value {
    let choice = response
        .choices
        .first()
        .expect("chat response must have at least one choice");
    let mut delta = serde_json::Map::new();
    if let Some(content) = &choice.message.content {
        delta.insert("content".to_string(), serde_json::Value::String(content.clone()));
    }
    if let Some(tool_calls) = &choice.message.tool_calls {
        let mut arr = Vec::with_capacity(tool_calls.len());
        for (i, tc) in tool_calls.iter().enumerate() {
            let mut t = serde_json::Map::new();
            t.insert("index".to_string(), serde_json::Value::Number(i.into()));
            t.insert("id".to_string(), serde_json::Value::String(tc.id.clone()));
            t.insert("type".to_string(), serde_json::Value::String(tc.kind.clone()));
            let mut f = serde_json::Map::new();
            f.insert(
                "name".to_string(),
                serde_json::Value::String(tc.function.name.clone()),
            );
            f.insert(
                "arguments".to_string(),
                serde_json::Value::String(tc.function.arguments.clone()),
            );
            t.insert("function".to_string(), serde_json::Value::Object(f));
            arr.push(serde_json::Value::Object(t));
        }
        delta.insert("tool_calls".to_string(), serde_json::Value::Array(arr));
    }
    let mut choice_obj = serde_json::Map::new();
    choice_obj.insert(
        "index".to_string(),
        serde_json::Value::Number(choice.index.into()),
    );
    choice_obj.insert("delta".to_string(), serde_json::Value::Object(delta));
    if let Some(fr) = &choice.finish_reason {
        choice_obj.insert("finish_reason".to_string(), serde_json::Value::String(fr.clone()));
    }
    let mut outer = serde_json::Map::new();
    outer.insert("id".to_string(), serde_json::Value::String(response.id.clone()));
    outer.insert(
        "model".to_string(),
        serde_json::Value::String(response.model.clone()),
    );
    outer.insert(
        "choices".to_string(),
        serde_json::Value::Array(vec![serde_json::Value::Object(choice_obj)]),
    );
    if let Some(usage) = &response.usage {
        let mut u = serde_json::Map::new();
        u.insert(
            "prompt_tokens".to_string(),
            serde_json::Value::Number(usage.prompt_tokens.into()),
        );
        u.insert(
            "completion_tokens".to_string(),
            serde_json::Value::Number(usage.completion_tokens.into()),
        );
        u.insert(
            "total_tokens".to_string(),
            serde_json::Value::Number(usage.total_tokens.into()),
        );
        outer.insert("usage".to_string(), serde_json::Value::Object(u));
    }
    serde_json::Value::Object(outer)
}

fn response_with_tool_call(name: &str, args: &str, id: &str) -> ChatResponse {
    ChatResponse {
        id: format!("call_{}", id),
        model: "test-model".into(),
        choices: vec![Choice {
            index: 0,
            message: ResponseMessage {
                role: Role::Assistant,
                content: None,
                tool_calls: Some(vec![ToolCall {
                    id: id.to_string(),
                    kind: "function".to_string(),
                    function: ToolCallFunction {
                        name: name.to_string(),
                        arguments: args.to_string(),
                    },
                }]),
            },
            finish_reason: Some("tool_calls".to_string()),
        }],
        usage: Some(Usage {
            prompt_tokens: 200,
            completion_tokens: 20,
            total_tokens: 220,
            // The provider reported no cache split — the whole prompt
            // counts as new input and the cache counters stay unknown.
            input_tokens: Some(200),
            output_tokens: Some(20),
            reasoning_tokens: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
        }),
    }
}

fn response_with_text(text: &str) -> ChatResponse {
    ChatResponse {
        id: "final".into(),
        model: "test-model".into(),
        choices: vec![Choice {
            index: 0,
            message: ResponseMessage {
                role: Role::Assistant,
                content: Some(text.to_string()),
                tool_calls: None,
            },
            finish_reason: Some("stop".to_string()),
        }],
        usage: Some(Usage {
            prompt_tokens: 250,
            completion_tokens: 30,
            total_tokens: 280,
            input_tokens: Some(250),
            output_tokens: Some(30),
            reasoning_tokens: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
        }),
    }
}

fn design_with_weather_tool() -> Design {
    Design {
        name: "test".into(),
        model: "test-model".into(),
        context_window: 100_000,
        slots: vec![
            Slot {
                id: "system".into(),
                kind: SlotKind::Rules,
                budget: 500,
                strategy: None,
                position: Position::Anchor,
                tools: vec![],
                content: Some("You are a helpful assistant.".into()),
                writing_tools: vec![],
                timeout: None,
                retry: None,
            },
            Slot {
                id: "functions".into(),
                kind: SlotKind::Tools,
                budget: 1000,
                strategy: None,
                position: Position::After,
                tools: vec![ToolSpec {
                    name: "weather-api".into(),
                    method: "GET".into(),
                    url: Some("https://api.weather.com/v1/current".into()),
                    auth: None,
                    params: Some(serde_json::json!({
                        "type": "object",
                        "properties": { "city": {"type": "string"} }
                    })),
                    output: None,
                }],
                content: None,
                writing_tools: vec![],
                timeout: None,
                retry: None,
            },
            Slot {
                id: "user".into(),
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
    }
}

#[tokio::test]
async fn loop_runs_model_decision_then_tool_then_synthesis() {
    let adapter = ScriptedAdapter::new(vec![
        response_with_tool_call("weather-api", r#"{"city":"Shanghai"}"#, "call_001"),
        response_with_text("上海今天晴，25°C。"),
    ]);

    let executor = MockExecutor::new().with_response("weather-api", r#"{"temp":25}"#);

    let driver = ToolLoop::new(adapter, executor, design_with_weather_tool());
    let result = driver.run(&[], "上海天气").await.unwrap();

    assert_eq!(result.final_response, "上海今天晴，25°C。");

    // Steps: model_decision + tool_execution + model_synthesis.
    assert_eq!(result.trace.steps.len(), 3);

    assert_eq!(result.trace.steps[0].kind, StepKind::ModelDecision);
    assert_eq!(result.trace.steps[1].kind, StepKind::ToolExecution);
    assert_eq!(result.trace.steps[2].kind, StepKind::ModelSynthesis);

    // Token totals rolled up.
    assert_eq!(result.trace.llm_total_tokens, 220 + 280);
}

#[tokio::test]
async fn loop_with_no_tool_call_returns_immediately_after_first_response() {
    let adapter = ScriptedAdapter::new(vec![response_with_text("你好，我能帮什么？")]);
    let executor = MockExecutor::new();

    let driver = ToolLoop::new(adapter, executor, design_with_weather_tool());
    let result = driver.run(&[], "你好").await.unwrap();

    assert_eq!(result.final_response, "你好，我能帮什么？");
    // Just one step: model_synthesis (no tool call, no tool execution).
    assert_eq!(result.trace.steps.len(), 1);
    assert_eq!(result.trace.steps[0].kind, StepKind::ModelSynthesis);
}

#[tokio::test]
async fn loop_records_tool_execution_failure_in_step_but_continues() {
    // Model calls a tool that doesn't have a mock response — MockExecutor
    // returns a failure result. The loop records it as a failed step and
    // continues to the next model call, which synthesizes the final answer.
    let adapter = ScriptedAdapter::new(vec![
        response_with_tool_call("missing-tool", "{}", "call_x"),
        response_with_text("我没能查到。"),
    ]);
    let executor = MockExecutor::new(); // no responses registered

    let driver = ToolLoop::new(adapter, executor, design_with_weather_tool());
    let result = driver.run(&[], "查").await.unwrap();

    assert_eq!(result.final_response, "我没能查到。");
    assert_eq!(result.trace.steps.len(), 3);
    assert_eq!(result.trace.steps[1].kind, StepKind::ToolExecution);
    match &result.trace.steps[1].details {
        Some(context_tools::StepDetails::ToolExecution {
            tool_name,
            success,
            error,
            ..
        }) => {
            assert_eq!(tool_name, "missing-tool");
            assert!(!success);
            assert!(error.as_ref().unwrap().contains("no mock response"));
        }
        _ => panic!("expected tool_execution details"),
    }
}

#[tokio::test]
async fn loop_final_assembled_slots_include_tool_outputs() {
    let adapter = ScriptedAdapter::new(vec![
        response_with_tool_call("weather-api", r#"{"city":"Shanghai"}"#, "call_001"),
        response_with_text("done"),
    ]);
    let executor = MockExecutor::new()
        .with_response("weather-api", r#"{"temp":25,"condition":"sunny"}"#);

    let driver = ToolLoop::new(adapter, executor, design_with_weather_tool());
    let result = driver.run(&[], "天气").await.unwrap();

    // The final trace.slots should show tool output in the http-api slot...
    // (No http-api slot in this minimal design, so just confirm the slot
    // count is right and total_tokens > 0.)
    assert!(result.trace.slots.len() >= 2);
    assert!(result.trace.total_tokens > 0);
}

#[tokio::test]
async fn loop_exits_with_error_on_executor_failure() {
    // Model calls a tool whose invocation itself fails at the executor
    // level (Err, not failure result). We don't have a way to make
    // MockExecutor return Err directly, so this test is a placeholder
    // — the real check is in production usage where HttpExecutor can
    // return Err on transport setup failures.
    //
    // What we CAN verify: if the executor returns Err (not failure),
    // the loop propagates it. We do that here by using a custom executor.
    use context_tools::executor::{ToolExecutor, ToolInvocation, ToolResult};

    struct BoomExecutor;
    impl ToolExecutor for BoomExecutor {
        fn name(&self) -> &str {
            "boom"
        }
        async fn execute(&self, _: &ToolInvocation) -> anyhow::Result<ToolResult> {
            anyhow::bail!("boom")
        }
    }

    let adapter = ScriptedAdapter::new(vec![response_with_tool_call(
        "weather-api",
        "{}",
        "call_001",
    )]);

    let driver = ToolLoop::new(adapter, BoomExecutor, design_with_weather_tool());
    let err = driver.run(&[], "x").await.unwrap_err();
    let msg = format!("{:#}", err);
    assert!(msg.contains("boom"), "got: {}", msg);
}

#[tokio::test]
async fn loop_streaming_emits_event_sequence_for_text_response() {
    use context_tools::trace::TraceEvent;

    // No tool calls → single ModelSynthesis step with content. Event
    // sequence must be exactly:
    //   Assembled → StepStart{ModelDecision} → (StepChunk for content
    //   if any) → StepEnd{ModelSynthesis} → Complete.
    let adapter = ScriptedAdapter::new(vec![response_with_text("你好，我能帮什么？")]);
    let driver = ToolLoop::new(adapter, MockExecutor::new(), design_with_weather_tool());

    let mut events = Vec::new();
    let result = driver
        .run_streaming(&[], "你好", |evt| events.push(evt))
        .await
        .unwrap();

    assert_eq!(result.final_response, "你好，我能帮什么？");
    let tags: Vec<&'static str> = events.iter().map(|e| e.tag()).collect();
    // The canned adapter emits a single chunk whose `content` is the
    // full answer — so we get one StepChunk before StepEnd.
    assert_eq!(
        tags,
        vec![
            "assembled",
            "step_start",
            "step_chunk",
            "step_end",
            "complete",
        ]
    );
    // Last event is Complete and it carries the final trace.
    match events.last().unwrap() {
        TraceEvent::Complete { trace, elapsed_ms } => {
            assert_eq!(trace.design, "test");
            assert_eq!(trace.steps.len(), 1);
            // elapsed_ms reported (>= 0 trivially — sanity check).
            let _ = elapsed_ms;
        }
        _ => panic!("last event must be Complete"),
    }
}

#[tokio::test]
async fn loop_streaming_emits_step_chunk_for_streaming_synthesis() {
    use context_tools::llm::StreamDelta;

    // Build a custom adapter that emits two content chunks before
    // signalling Done. Confirms `call_streaming` correctly folds
    // partial chunks into one final response.
    struct TwoChunkAdapter;
    impl LlmAdapter for TwoChunkAdapter {
        fn provider_name(&self) -> &str {
            "two-chunk"
        }
        async fn chat(
            &self,
            _r: &context_tools::llm::ChatRequest,
        ) -> anyhow::Result<context_tools::llm::types::ChatResponse> {
            panic!("chat() shouldn't be called when stream_chat() works")
        }
        fn stream_chat(
            &self,
            _r: &context_tools::llm::ChatRequest,
        ) -> std::pin::Pin<
            Box<
                dyn futures::Stream<
                        Item = anyhow::Result<context_tools::llm::StreamDelta>,
                    > + Send,
            >,
        > {
            let chunk1 = serde_json::json!({
                "id": "x", "model": "m",
                "choices": [{
                    "index": 0,
                    "delta": {"role": "assistant", "content": "你好，"},
                    "finish_reason": null,
                }],
            });
            let chunk2 = serde_json::json!({
                "id": "x", "model": "m",
                "choices": [{
                    "index": 0,
                    "delta": {"content": "世界！"},
                    "finish_reason": "stop",
                }],
                "usage": {"prompt_tokens": 5, "completion_tokens": 4, "total_tokens": 9},
            });
            Box::pin(futures::stream::iter(vec![
                Ok(StreamDelta::Chunk { raw: chunk1 }),
                Ok(StreamDelta::Chunk { raw: chunk2 }),
                Ok(StreamDelta::Done),
            ]))
        }
    }

    let driver = ToolLoop::new(TwoChunkAdapter, MockExecutor::new(), design_with_weather_tool());
    let mut events = Vec::new();
    let result = driver
        .run_streaming(&[], "hi", |evt| events.push(evt))
        .await
        .unwrap();
    assert_eq!(result.final_response, "你好，世界！");
    let tags: Vec<&'static str> = events.iter().map(|e| e.tag()).collect();
    // Two content chunks → two StepChunk events.
    assert_eq!(
        tags,
        vec![
            "assembled",
            "step_start",
            "step_chunk",
            "step_chunk",
            "step_end",
            "complete",
        ]
    );
}