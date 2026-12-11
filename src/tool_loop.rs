//! Tool loop — drives the model ↔ tools cycle for one user turn.
//!
//! Flow:
//!
//! 1. Assemble the current context (system + history + user + any
//!    pre-existing tool outputs).
//! 2. Build a [`ChatRequest`] from the assembled slots + the design's
//!    `tools[]`.
//! 3. Call the LLM.
//! 4. Record the step (`ModelDecision` or `ModelSynthesis`).
//! 5. If the response had `tool_calls`:
//!    - For each `tool_call`, build a [`ToolInvocation`], run the
//!      [`ToolExecutor`], record the `ToolExecution` step.
//!    - Append an `assistant` message carrying the `tool_calls` AND
//!      `tool` messages carrying the results to the running message
//!      list.
//!    - Loop.
//! 6. Else (no tool calls): the response is the final answer; emit
//!    `ModelSynthesis` and stop.
//!
//! The loop bails early on:
//! - Step count exceeding `max_steps` (default 8) — protects against
//!   runaway tool loops.
//! - Any LLM call failing — propagated as `anyhow::Error`.
//! - A tool execution returning `Err` (executor-level failure) —
//!   propagated. Tool-level failures (`success: false`) are recorded
//!   as a step but do not stop the loop; the model can decide how to
//!   react.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use anyhow::Result;
use futures::StreamExt;

use crate::assembler::{assemble, TokenEstimator};
use crate::executor::{ToolExecutor, ToolInvocation};
use crate::llm::openai_compat::{messages_from_assembled, tool_result_message, tools_from_slot};
use crate::llm::sse::StreamDelta;
use crate::llm::types::{ChatRequest, Choice, Message, ResponseMessage, Role, ToolCall};
use crate::llm::LlmAdapter;
use crate::trace::{Step, StepDetails, StepKind, Trace, TraceEvent, Turn};
use crate::types::Design;

/// Default max steps per turn. Generous enough for most agent loops;
/// prevents pathological infinite tool loops from burning the budget.
pub const DEFAULT_MAX_STEPS: usize = 8;

/// Driver that owns the model + executor and runs one turn.
pub struct ToolLoop<A: LlmAdapter, E: ToolExecutor> {
    adapter: A,
    executor: E,
    design: Design,
    estimator: Box<dyn TokenEstimator + Send + Sync>,
    max_steps: usize,
    /// Tools slot from the design (used to build request `tools[]`).
    tools_slot: Option<crate::types::Slot>,
    /// Optional persistence sink. When set, every successful run
    /// is saved after the loop completes. Failures here are logged
    /// but never block the loop result.
    store: Option<crate::store::Store>,
    /// Source path of the design (used when writing to the store
    /// for traceability — purely informational).
    design_path: Option<String>,
}

impl<A: LlmAdapter, E: ToolExecutor> ToolLoop<A, E> {
    pub fn new(adapter: A, executor: E, design: Design) -> Self {
        Self::with_estimator(
            adapter,
            executor,
            design,
            Box::new(crate::assembler::CharEstimator),
        )
    }

    /// Like `new` but takes a custom token estimator. Use this to
    /// plug in [`crate::tokenize::TiktokenEstimator`] for accurate
    /// token counts in the produced trace.
    pub fn with_estimator(
        adapter: A,
        executor: E,
        design: Design,
        estimator: Box<dyn TokenEstimator + Send + Sync>,
    ) -> Self {
        let tools_slot = design
            .slots
            .iter()
            .find(|s| s.kind == crate::types::SlotKind::Tools)
            .cloned();
        Self {
            adapter,
            executor,
            design,
            estimator,
            max_steps: DEFAULT_MAX_STEPS,
            tools_slot,
            store: None,
            design_path: None,
        }
    }

    /// Enable auto-save to a [`crate::store::Store`] after each
    /// successful run. `design_path` is stored alongside for
    /// traceability ("this trace came from design X at path Y").
    ///
    /// Store failures are non-fatal — they log a warning and the
    /// loop still returns its [`LoopResult`].
    pub fn with_store(
        mut self,
        store: crate::store::Store,
        design_path: impl Into<String>,
    ) -> Self {
        self.store = Some(store);
        self.design_path = Some(design_path.into());
        self
    }

    pub fn with_max_steps(mut self, n: usize) -> Self {
        self.max_steps = n;
        self
    }

    /// Run one user turn. Returns the final trace (with steps) and
    /// the model's final assistant text content.
    ///
    /// This is the non-streaming entry point. For incremental
    /// updates (used by the Tauri UI), see [`Self::run_streaming`].
    pub async fn run(
        &self,
        history: &[Turn],
        user_input: &str,
    ) -> Result<LoopResult> {
        let mut sink = |_evt: TraceEvent| {};
        self.run_with_sink(history, user_input, &mut sink).await
    }

    /// Run one user turn, emitting [`TraceEvent`]s as the loop makes
    /// progress. Use this from the Tauri command handler so the
    /// frontend can render a "typewriter" on the synthesis step.
    ///
    /// `sink` is called once per event; failures there are not
    /// surfaced (the loop completes even if the UI dropped the
    /// connection). The order is:
    ///
    /// 1. `Assembled` — once, after initial slot assembly
    /// 2. `StepStart { kind: ModelDecision }` — per LLM call
    /// 3. (For each tool call) `StepStart { kind: ToolExecution }` + `StepEnd`
    /// 4. `StepEnd { kind: ModelDecision }` after the response arrives
    /// 5. Either: `StepStart { kind: ModelSynthesis }` followed by
    ///    `StepChunk` deltas and `StepEnd` (final iteration), OR
    ///    loop back to step 2 (tool-call iterations).
    /// 6. `Complete` at the end, or `Error` if something failed.
    ///
    /// `run_with_sink` is the underlying engine and is `pub(crate)`
    /// so the streaming entry point and the non-streaming entry can
    /// share code without exposing the implementation detail.
    pub async fn run_streaming(
        &self,
        history: &[Turn],
        user_input: &str,
        mut sink: impl FnMut(TraceEvent) + Send,
    ) -> Result<LoopResult> {
        self.run_with_sink(history, user_input, &mut sink).await
    }

    /// Common engine for [`run`] and [`run_streaming`]. The `sink`
    /// callback is invoked for each incremental event the loop wants
    /// to publish; non-streaming callers pass a no-op closure.
    async fn run_with_sink(
        &self,
        history: &[Turn],
        user_input: &str,
        sink: &mut (dyn FnMut(TraceEvent) + Send),
    ) -> Result<LoopResult> {
        let started = Instant::now();
        let mut steps: Vec<Step> = Vec::new();
        let mut tool_outputs: HashMap<String, String> = HashMap::new();
        let mut llm_total_tokens: u64 = 0;
        // This run's LLM-call usage records. They are written into the
        // normalized usage table right after the run is stored, so
        // "my own sessions" and imported external sessions end up in
        // the same table and can be aggregated side by side.
        let mut usage_records: Vec<crate::usage::UsageRecord> = Vec::new();
        let mut step_index = 0usize;
        // Tracks the step index we're currently narrating via the sink,
        // so StepChunk events can be tagged correctly. `None` while
        // we're between steps or after the final StepEnd.
        let mut streaming_step: Option<usize> = None;

        // Build initial request: assemble context from history + user_input
        // (no tool outputs yet — those land after the first tool loop iteration).
        let trace0 = assemble(
            &self.design,
            history,
            user_input,
            &tool_outputs,
            self.estimator.as_ref(),
        );
        sink(TraceEvent::Assembled {
            slots: trace0.slots.clone(),
            total_tokens: trace0.total_tokens,
            llm_total_tokens: 0,
        });
        let messages = messages_from_assembled(&trace0.slots);

        // Initial LLM call uses design.tools.
        let initial_tools = self
            .tools_slot
            .as_ref()
            .map(|s| tools_from_slot(s))
            .unwrap_or_default();

        let mut current_request = ChatRequest::new(&self.design.model, messages.clone())
            .with_tools(initial_tools);

        loop {
            if step_index >= self.max_steps {
                let msg = format!(
                    "tool loop exceeded max_steps={} (likely a runaway loop)",
                    self.max_steps
                );
                sink(TraceEvent::Error {
                    message: msg.clone(),
                    step_index: streaming_step,
                });
                anyhow::bail!(msg);
            }
            step_index += 1;

            // step_index is the LLM-call counter (the loop bound).
            // Tool execution steps reuse the same numeric id as the
            // model_decision that triggered them — the kind tag in the
            // Step tells them apart. Each tool execution gets its own
            // Step entry but they all share the parent decision's id.
            let llm_step_index = step_index;

            let step_start = Instant::now();

            // Heuristic for "this call is the final one" — the model
            // didn't ask for tools last iteration, so the response
            // here is the final synthesis and we can stream it.
            // To stay simple: stream every LLM call. Decision steps
            // just won't emit content chunks because the model
            // rarely writes prose before deciding to call tools.
            // (OpenAI emits empty `content` deltas for tool-call steps.)
            sink(TraceEvent::StepStart {
                step_index,
                kind: StepKind::ModelDecision,
            });
            streaming_step = Some(step_index);

            // For now, always streaming. The streaming pipeline also
            // collects tool_calls deltas — so we get the same data as
            // a non-stream call, just with content deltas as a bonus.
            let mut chunk_sink = |delta: &str| {
                if delta.is_empty() {
                    return;
                }
                sink(TraceEvent::StepChunk {
                    step_index,
                    delta: delta.to_string(),
                });
            };
            let (response, response_text) = match self
                .call_streaming(&current_request, &mut chunk_sink)
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    let msg = format!("LLM call failed: {}", e);
                    sink(TraceEvent::Error {
                        message: msg.clone(),
                        step_index: streaming_step,
                    });
                    return Err(e);
                }
            };

            // Once we've gathered the response text, this LLM call's
            // kind might actually be ModelSynthesis (text, no tools).
            // We decide after seeing tool_calls.
            let step_latency = step_start.elapsed();
            // One timestamp for the step *and* for its usage record,
            // so a later backfill of the stored trace reproduces the
            // same idempotency key.
            let step_timestamp =
                chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);

            // The provider's usage report. The non-streaming and the
            // streaming path build the very same shape, so the six
            // normalized counters never diverge between them.
            let usage = response.usage.clone();
            if let Some(u) = &usage {
                llm_total_tokens += u.total_tokens as u64;
                // Collect this call's usage; it is written into the
                // normalized usage table as soon as the run is saved
                // (see the end of this function).
                usage_records.push(crate::usage::UsageRecord {
                    source: crate::usage::AgentSource::SelfRuns,
                    source_row_id: None,
                    // The run id is only known once the run has been
                    // stored — it is filled in below.
                    session_id: String::new(),
                    turn_id: Some(format!("step-{step_index}")),
                    agent_name: None,
                    model: Some(self.design.model.clone()),
                    ts_ms: crate::usage::self_runs::parse_timestamp_ms(&step_timestamp),
                    input_tokens: u.input_tokens.map(|v| v as u64),
                    output_tokens: u.output_tokens.map(|v| v as u64),
                    reasoning_tokens: u.reasoning_tokens.map(|v| v as u64),
                    cache_read_tokens: u.cache_read_tokens.map(|v| v as u64),
                    cache_write_tokens: u.cache_write_tokens.map(|v| v as u64),
                    latency_ms: Some(step_latency.as_millis() as u64),
                });
            }

            // Branch on whether the model wants to call tools.
            let tool_calls = response
                .first_tool_calls()
                .map(|c| c.to_vec())
                .unwrap_or_default();

            if !tool_calls.is_empty() {
                // Record the decision step.
                let step = Step {
                    step_index,
                    kind: StepKind::ModelDecision,
                    timestamp: step_timestamp.clone(),
                    latency_ms: step_latency.as_millis() as u64,
                    prompt_tokens: usage.as_ref().map(|u| u.prompt_tokens),
                    completion_tokens: usage.as_ref().map(|u| u.completion_tokens),
                    total_tokens: usage.as_ref().map(|u| u.total_tokens),
                    input_tokens: usage.as_ref().and_then(|u| u.input_tokens),
                    reasoning_tokens: usage.as_ref().and_then(|u| u.reasoning_tokens),
                    cache_read_tokens: usage.as_ref().and_then(|u| u.cache_read_tokens),
                    cache_write_tokens: usage.as_ref().and_then(|u| u.cache_write_tokens),
                    details: Some(StepDetails::ModelDecision {
                        messages_count: current_request.messages.len(),
                        tool_calls_count: tool_calls.len(),
                        finish_reason: response
                            .choices
                            .first()
                            .and_then(|c| c.finish_reason.clone()),
                    }),
                };
                sink(TraceEvent::StepEnd {
                    step_index,
                    step: step.clone(),
                });
                steps.push(step);
                streaming_step = None;

                // Run each tool.
                let mut tool_messages: Vec<Message> = Vec::new();
                for tc in &tool_calls {
                    let arguments: serde_json::Value =
                        serde_json::from_str(&tc.function.arguments).unwrap_or(serde_json::Value::Null);

                    let tool_step_start = Instant::now();
                    sink(TraceEvent::StepStart {
                        step_index: llm_step_index,
                        kind: StepKind::ToolExecution,
                    });
                    streaming_step = Some(llm_step_index);

                    let invocation = ToolInvocation::new(&tc.function.name, arguments.clone());
                    let exec_result = match self.executor.execute(&invocation).await {
                        Ok(r) => r,
                        Err(e) => {
                            let msg = format!("tool {} failed: {}", tc.function.name, e);
                            sink(TraceEvent::Error {
                                message: msg.clone(),
                                step_index: streaming_step,
                            });
                            return Err(e);
                        }
                    };
                    let tool_step_latency = tool_step_start.elapsed();

                    tool_outputs.insert(tc.function.name.clone(), exec_result.content.clone());

                    // Tool executions share `llm_step_index` with the model
                    // decision that triggered them. The Step's `kind` tag
                    // tells them apart.
                    let tool_step = Step {
                        step_index: llm_step_index,
                        kind: StepKind::ToolExecution,
                        timestamp: step_timestamp.clone(),
                        latency_ms: tool_step_latency.as_millis() as u64,
                        prompt_tokens: None,
                        completion_tokens: None,
                        total_tokens: None,
                        input_tokens: None,
                        reasoning_tokens: None,
                        cache_read_tokens: None,
                        cache_write_tokens: None,
                        details: Some(StepDetails::ToolExecution {
                            tool_name: tc.function.name.clone(),
                            arguments,
                            success: exec_result.success,
                            content_preview: preview(&exec_result.content, 500),
                            error: exec_result.error.clone(),
                            http_method: None,
                            http_url: None,
                        }),
                    };
                    sink(TraceEvent::StepEnd {
                        step_index: llm_step_index,
                        step: tool_step.clone(),
                    });
                    steps.push(tool_step);
                    streaming_step = None;

                    tool_messages.push(tool_result_message(&tc.id, &exec_result.content));
                }

                // Round-trip the model's prior assistant message + the tool results
                // back into the messages list for the next LLM call.
                let prior_assistant = Message {
                    role: Role::Assistant,
                    content: response.first_content().map(|s| s.to_string()),
                    tool_call_id: None,
                    tool_calls: Some(tool_calls.clone()),
                };
                let mut next_messages = current_request.messages.clone();
                next_messages.push(prior_assistant);
                next_messages.extend(tool_messages);

                // Rebuild request — drop tools[] after the first call so the
                // model knows to synthesize. Most providers accept tools
                // continuing, but explicit is friendlier.
                current_request = ChatRequest::new(&self.design.model, next_messages);
                continue;
            }

            // No tool calls → final response. Emit it as a ModelSynthesis step.
            let final_text = if response_text.is_empty() {
                response.first_content().unwrap_or("").to_string()
            } else {
                response_text
            };
            let synthesis_step = Step {
                step_index,
                kind: StepKind::ModelSynthesis,
                timestamp: step_timestamp.clone(),
                latency_ms: step_latency.as_millis() as u64,
                prompt_tokens: usage.as_ref().map(|u| u.prompt_tokens),
                completion_tokens: usage.as_ref().map(|u| u.completion_tokens),
                total_tokens: usage.as_ref().map(|u| u.total_tokens),
                input_tokens: usage.as_ref().and_then(|u| u.input_tokens),
                reasoning_tokens: usage.as_ref().and_then(|u| u.reasoning_tokens),
                cache_read_tokens: usage.as_ref().and_then(|u| u.cache_read_tokens),
                cache_write_tokens: usage.as_ref().and_then(|u| u.cache_write_tokens),
                details: Some(StepDetails::ModelSynthesis {
                    content: final_text.clone(),
                    finish_reason: response
                        .choices
                        .first()
                        .and_then(|c| c.finish_reason.clone()),
                }),
            };
            sink(TraceEvent::StepEnd {
                step_index,
                step: synthesis_step.clone(),
            });
            steps.push(synthesis_step);
            break;
        }

        // Final assembly: recompute slots with all tool_outputs in place
        // so the trace shows the context the model actually saw on its
        // final step.
        let mut final_trace = assemble(
            &self.design,
            history,
            user_input,
            &tool_outputs,
            self.estimator.as_ref(),
        );
        final_trace.steps = steps;
        final_trace.llm_total_tokens = llm_total_tokens;

        // Pull final_response first so we can pass it to save_trace.
        let final_response = final_trace
            .steps
            .iter()
            .rev()
            .find_map(|s| match &s.details {
                Some(StepDetails::ModelSynthesis { content, .. }) => Some(content.clone()),
                _ => None,
            })
            .unwrap_or_default();

        // Auto-save to the store if configured. Failure is logged
        // but never blocks the loop result.
        if let Some(store) = &self.store {
            let path = self.design_path.as_deref().unwrap_or("");
            match store.save_trace(path, &final_response, &final_trace) {
                Ok(run_id) => {
                    // Write this run's usage into the normalized usage
                    // table. The counters come straight from the
                    // provider responses captured above — not from
                    // re-parsing the stored trace.
                    let records: Vec<crate::usage::UsageRecord> = usage_records
                        .iter()
                        .map(|r| crate::usage::UsageRecord {
                            session_id: crate::usage::self_runs::SelfRuns::session_id_for_run(run_id),
                            ..r.clone()
                        })
                        .collect();
                    if let Err(e) = store.save_usage_records(&records) {
                        tracing::warn!(
                            error = %e,
                            "failed to write usage records to store (run is still saved)"
                        );
                    }
                }
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        "failed to save run to store (loop result is still returned)"
                    );
                }
            }
        }

        // Emit the final Complete event before returning.
        sink(TraceEvent::Complete {
            trace: final_trace.clone(),
            elapsed_ms: started.elapsed().as_millis() as u64,
        });

        Ok(LoopResult {
            final_response,
            trace: final_trace,
            elapsed: started.elapsed(),
        })
    }

    /// Call the LLM with SSE streaming. Accumulates the response and
    /// hands each content delta to `on_content_chunk` (text only —
    /// reasoning, tool_calls, etc. are folded silently).
    ///
    /// Returns the assembled [`ChatResponse`] so existing call sites
    /// can read finish_reason, tool_calls, and usage unchanged.
    async fn call_streaming(
        &self,
        req: &ChatRequest,
        on_content_chunk: &mut (dyn FnMut(&str) + Send),
    ) -> Result<(crate::llm::types::ChatResponse, String)> {
        let mut content_acc = String::new();
        let mut role_acc: Option<String> = None;
        // tool_calls[].function.arguments accumulates across chunks; we
        // keep one entry per index, with `id` and `function.name` set on
        // the first chunk that mentions them.
        let mut tool_calls: std::collections::BTreeMap<usize, ToolCall> = Default::default();
        let mut model_id = String::new();
        let mut response_id = String::new();
        let mut finish_reason: Option<String> = None;
        let mut usage: Option<crate::llm::types::Usage> = None;

        let mut stream = self.adapter.stream_chat(req);
        while let Some(item) = stream.next().await {
            let delta = match item? {
                StreamDelta::Done => break,
                StreamDelta::Chunk { raw } => raw,
            };
            if let Some(s) = delta.get("id").and_then(|v| v.as_str()) {
                response_id = s.to_string();
            }
            if let Some(s) = delta.get("model").and_then(|v| v.as_str()) {
                model_id = s.to_string();
            }
            if let Some(usage_obj) = delta.get("usage") {
                if usage_obj.is_object() {
                    // Built through the very same constructor the
                    // non-streaming path uses, so both paths report
                    // the same six counters for the same usage object.
                    usage = crate::llm::types::Usage::from_json(usage_obj);
                }
            }
            // Per OpenAI spec, the choice we care about is choices[0].
            let Some(choice) = delta.get("choices").and_then(|c| c.as_array()).and_then(|a| a.first()) else {
                continue;
            };
            if let Some(d) = choice.get("delta") {
                if let Some(s) = d.get("role").and_then(|v| v.as_str()) {
                    role_acc.get_or_insert_with(|| s.to_string());
                }
                if let Some(s) = d.get("content").and_then(|v| v.as_str()) {
                    content_acc.push_str(s);
                    on_content_chunk(s);
                }
                if let Some(arr) = d.get("tool_calls").and_then(|t| t.as_array()) {
                    for tc_delta in arr {
                        let idx = tc_delta.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                        let entry = tool_calls.entry(idx).or_insert_with(|| ToolCall {
                            id: String::new(),
                            kind: "function".to_string(),
                            function: crate::llm::types::ToolCallFunction {
                                name: String::new(),
                                arguments: String::new(),
                            },
                        });
                        if let Some(s) = tc_delta.get("id").and_then(|v| v.as_str()) {
                            entry.id = s.to_string();
                        }
                        if let Some(s) = tc_delta["function"]["name"].as_str() {
                            entry.function.name.push_str(s);
                        }
                        if let Some(s) = tc_delta["function"]["arguments"].as_str() {
                            entry.function.arguments.push_str(s);
                        }
                        if let Some(s) = tc_delta.get("type").and_then(|v| v.as_str()) {
                            entry.kind = s.to_string();
                        }
                    }
                }
            }
            if let Some(fr) = choice.get("finish_reason").and_then(|v| v.as_str()) {
                finish_reason = Some(fr.to_string());
            }
        }

        let tool_calls_vec: Vec<ToolCall> = tool_calls.into_values().collect();
        let resp = crate::llm::types::ChatResponse {
            id: response_id,
            model: model_id,
            choices: vec![Choice {
                index: 0,
                message: ResponseMessage {
                    role: match role_acc.as_deref() {
                        Some("assistant") => Role::Assistant,
                        Some("user") => Role::User,
                        Some("system") => Role::System,
                        Some("tool") => Role::Tool,
                        _ => Role::Assistant,
                    },
                    content: if content_acc.is_empty() {
                        None
                    } else {
                        Some(content_acc.clone())
                    },
                    tool_calls: if tool_calls_vec.is_empty() {
                        None
                    } else {
                        Some(tool_calls_vec)
                    },
                },
                finish_reason,
            }],
            usage,
        };
        Ok((resp, content_acc))
    }
}

/// What one run of the loop produced.
#[derive(Debug)]
pub struct LoopResult {
    /// The model's final assistant text (extracted from the
    /// last `ModelSynthesis` step).
    pub final_response: String,
    /// The complete trace, including steps and the final assembled context.
    pub trace: Trace,
    /// Total wall-clock duration of the loop.
    pub elapsed: Duration,
}

fn preview(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars).collect();
    out.push_str("...");
    out
}
