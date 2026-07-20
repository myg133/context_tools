//! Multi-turn REPL persistence layer.
//!
//! A [`MultiTurnSession`] is a thin façade over a [`Store`] conversation
//! id + the per-turn machinery required to:
//!
//! 1. Load prior turns from SQLite and rehydrate them into the
//!    [`Turn`] history [`ToolLoop`] expects.
//! 2. Append a fresh user turn to the conversation.
//! 3. Drive the loop and capture the assistant's reply.
//! 4. Persist the assistant turn (with the full Trace JSON) so the
//!    chat survives app restarts.
//!
//! The session is **not** itself thread-safe — each session wraps a
//! single conversation; the Store underneath handles concurrent
//! access. If you need concurrent flows, give each one its own
//! session.
//!
//! The layer deliberately stays stateless about adapters and
//! executors (those live in the caller). It owns the persistence
//! surface and nothing else.

use anyhow::{Context, Result};

use crate::assembler::TokenEstimator;
use crate::executor::ToolExecutor;
use crate::llm::LlmAdapter;
use crate::store::Store;
use crate::tool_loop::ToolLoop;
use crate::trace::{Trace, TraceEvent, Turn};

/// One persisted conversation. The `id` is the SQLite row id; the
/// `design_path` is fixed for the conversation's lifetime — switching
/// designs mid-conversation would invalidate the assembly slot set.
#[derive(Debug, Clone)]
pub struct MultiTurnSession {
    store: Store,
    conversation_id: i64,
    design_path: String,
    model: String,
}

impl MultiTurnSession {
    /// Reopen an existing conversation by id. Returns `Ok(None)` if
    /// no row with that id exists; `Ok(Some)` otherwise.
    pub fn open(store: Store, conversation_id: i64) -> Result<Option<Self>> {
        let (design_path, model) = {
            let conn = store.lock();
            let mut stmt = conn
                .prepare_cached("SELECT design_path, model FROM conversations WHERE id = ?1")
                .context("preparing open_conversation")?;
            let mut rows = stmt
                .query(rusqlite::params![conversation_id])
                .context("querying open_conversation")?;
            match rows.next().context("opening conversation row")? {
                Some(row) => (row.get::<_, String>(0)?, row.get::<_, String>(1)?),
                None => return Ok(None),
            }
        };
        Ok(Some(Self {
            store,
            conversation_id,
            design_path,
            model,
        }))
    }

    /// Create a fresh conversation row, then open it as a session.
    /// Returns the id of the newly-created row.
    pub fn create(
        store: Store,
        design_path: &str,
        title: &str,
        model: &str,
    ) -> Result<Self> {
        let id = store.create_conversation(design_path, title, model)?;
        Self::open(store, id).map(|opt| opt.expect("row just created must exist"))
    }

    /// Convenience: open the default `~/.ct/runs.db`, list
    /// conversations for this design, and either return the most
    /// recent one or create a new conversation. Most useful for the
    /// "start a REPL session" entry point.
    pub fn create_or_open_latest(
        design_path: &str,
        title: &str,
        model: &str,
    ) -> Result<Self> {
        let store = Store::open_default().context("opening default store")?;
        // Look for an existing conversation for this design. If we
        // find one, reuse it. Otherwise create.
        let summaries = store.list_conversations(design_path, 1)?;
        let id = match summaries.into_iter().next() {
            Some(s) => s.id,
            None => store.create_conversation(design_path, title, model)?,
        };
        Self::open(store, id).map(|opt| opt.expect("just-created row must exist"))
    }

    pub fn conversation_id(&self) -> i64 {
        self.conversation_id
    }

    pub fn design_path(&self) -> &str {
        &self.design_path
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Load all turns in display order and rehydrate them into the
    /// [`Turn`] history expected by [`ToolLoop`]. Used at the
    /// beginning of each `send_user_turn` call so the LLM sees the
    /// full prior conversation.
    pub fn load_history(&self) -> Result<Vec<Turn>> {
        let records = self.store.get_turns(self.conversation_id)?;
        let mut history = Vec::new();
        let mut user_buf: Option<String> = None;
        // We pair each user turn with the immediately-following
        // assistant turn (if any). The store gives us all turns; we
        // sort by `turn_index` to ensure ordering.
        let mut ordered = records;
        ordered.sort_by_key(|t| t.turn_index);
        for t in ordered {
            match t.role.as_str() {
                "user" => {
                    // If we have a pending user_buf without an
                    // assistant reply, push it as a Turn anyway —
                    // better to ship history with a missing assistant
                    // than to drop the user's question.
                    if let Some(u) = user_buf.take() {
                        history.push(Turn {
                            user: u,
                            assistant: String::new(),
                        });
                    }
                    user_buf = Some(t.content);
                }
                "assistant" => {
                    let user = user_buf.take().unwrap_or_default();
                    history.push(Turn {
                        user,
                        assistant: t.content,
                    });
                }
                other => {
                    tracing::warn!(role = %other, "ignoring unknown turn role in conversation");
                }
            }
        }
        if let Some(u) = user_buf.take() {
            history.push(Turn {
                user: u,
                assistant: String::new(),
            });
        }
        Ok(history)
    }

    /// Append a user turn (before the LLM runs) and run the loop
    /// with the freshly-rehydrated history. Stream [`TraceEvent`]s
    /// to `on_event` while the loop runs.
    ///
    /// On success, persists the assistant reply + full trace JSON
    /// as a paired turn. The returned [`crate::tool_loop::LoopResult`]
    /// carries the same data the streaming command returns in
    /// non-session mode.
    pub async fn send_user_turn<A, E, F>(
        &self,
        design: &crate::Design,
        user_input: &str,
        adapter: A,
        executor: E,
        estimator: Box<dyn TokenEstimator + Send + Sync>,
        mut on_event: F,
    ) -> Result<crate::tool_loop::LoopResult>
    where
        A: LlmAdapter,
        E: ToolExecutor,
        F: FnMut(TraceEvent) + Send,
    {
        // 1. Persist the user turn first (turn_index = next).
        let history = self.load_history()?;
        let next_index = history.len() as u32;
        self.store
            .add_turn(self.conversation_id, "user", user_input, next_index, None)
            .context("persisting user turn")?;

        // 2. Build the driver and run. The driver holds the Store
        //    for run-level auto-save (which we already wire
        //    unconditionally) but the assistant-turn persistence
        //    happens here, in the session, so the trace JSON is
        //    tagged with the conversation id.
        let driver =
            ToolLoop::with_estimator(adapter, executor, design.clone(), estimator);

        // Run with streaming sink. Capture the trace_json from the
        // Complete event so we can persist it after.
        let mut trace_json_capture: Option<String> = None;
        let result = driver
            .run_streaming(&history, user_input, |evt| {
                // Save the trace JSON when we see Complete.
                if let TraceEvent::Complete { trace, .. } = &evt {
                    if let Ok(s) = serde_json::to_string(trace) {
                        trace_json_capture = Some(s);
                    }
                }
                on_event(evt);
            })
            .await?;

        // 3. Persist the assistant turn (turn_index = next_index + 1
        //    *if* the user turn didn't get its own row — we did just
        //    add one, so the assistant goes at next_index + 1).
        let assistant_index = next_index + 1;
        let trace_json_ref = trace_json_capture.as_deref();
        self.store
            .add_turn(
                self.conversation_id,
                "assistant",
                &result.final_response,
                assistant_index,
                trace_json_ref,
            )
            .context("persisting assistant turn")?;

        Ok(result)
    }

    /// Persist a complete (and its `Trace`) against this session.
    /// Useful when the caller ran the loop independently and just
    /// wants to attach the assistant turn afterwards (e.g. when
    /// the Tauri command runs the loop in a streaming context and
    /// finishes the persistence itself rather than calling
    /// [`Self::send_user_turn`]).
    pub fn append_assistant_turn(
        &self,
        user_index: u32,
        final_response: &str,
        trace: &Trace,
    ) -> Result<i64> {
        let trace_json = serde_json::to_string(trace).context("serializing trace for persistence")?;
        self.store.add_turn(
            self.conversation_id,
            "assistant",
            final_response,
            user_index + 1,
            Some(&trace_json),
        )
    }

    /// Persist a user turn ahead of a pending assistant reply.
    pub fn append_user_turn(&self, content: &str, turn_index: u32) -> Result<i64> {
        self.store
            .add_turn(self.conversation_id, "user", content, turn_index, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_store() -> Store {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("ct-multi-turn-{nanos}.db"));
        Store::open(&path).unwrap()
    }

    #[test]
    fn create_then_reopen_session() {
        let store = tmp_store();
        let design_path = "/examples/weather-agent.yaml";
        let id = store
            .create_conversation(design_path, "smoke test", "qwen36-27B")
            .unwrap();
        assert!(id > 0);
        // Reopen via open()
        let session = MultiTurnSession::open(store.clone(), id).unwrap().unwrap();
        assert_eq!(session.conversation_id(), id);
        assert_eq!(session.design_path(), design_path);
        assert_eq!(session.model(), "qwen36-27B");
    }

    #[test]
    fn list_conversations_returns_recent_first() {
        let store = tmp_store();
        let design_path = "/examples/weather-agent.yaml";
        store
            .create_conversation(design_path, "first", "m1")
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100)); // ISO second resolution
        let id2 = store
            .create_conversation(design_path, "second", "m2")
            .unwrap();
        let list = store.list_conversations(design_path, 10).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, id2);
        assert_eq!(list[1].title, "first");
    }

    #[test]
    fn add_turn_pair_round_trips_to_history() {
        let store = tmp_store();
        let id = store
            .create_conversation("/x.yaml", "round-trip", "m")
            .unwrap();
        let _uidx = store.add_turn(id, "user", "hi", 0, None).unwrap();
        let _aidx = store
            .add_turn(id, "assistant", "hello!", 1, Some(r#"{"trace":"v"}"#))
            .unwrap();
        let session = MultiTurnSession::open(store.clone(), id).unwrap().unwrap();
        let history = session.load_history().unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].user, "hi");
        assert_eq!(history[0].assistant, "hello!");
    }

    #[test]
    fn delete_conversation_removes_turns_via_cascade() {
        let store = tmp_store();
        let id = store
            .create_conversation("/x.yaml", "to-delete", "m")
            .unwrap();
        store.add_turn(id, "user", "u", 0, None).unwrap();
        store.add_turn(id, "assistant", "a", 1, None).unwrap();
        assert!(store.delete_conversation(id).unwrap());
        // Session should now return None when reopened.
        assert!(MultiTurnSession::open(store.clone(), id).unwrap().is_none());
    }
}
