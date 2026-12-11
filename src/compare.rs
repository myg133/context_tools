//! Run two variants side-by-side and emit parallel [`TraceEvent`]s.
//!
//! v0.6.0 ships the "Compare" mode: identical user input runs against
//! two designs (or two configurations of the same design) and the
//! frontend gets parallel updates tagged by `CompareSide::Left` /
//! `Right`. After both arms emit `TraceEvent::Complete`, the
//! comparison layer emits a single `CompareEvent::Complete` carrying
//! both final `Trace`s so the renderer can build the side-by-side
//! summary without tracking two parallel state machines.
//!
//! ## Parallel execution
//!
//! The two arms run in parallel via [`tokio::join!`]. Errors from
//! either arm abort the comparison — there's no point producing a
//! half-diff if only one arm came back. The shared `on_event`
//! callback is `Sync + Send` because both arms drive it
//! concurrently; we serialize each arm's events through a
//! `tokio::sync::mpsc` channel whose receiver is the single
//! producer for the user-facing [`CompareEvent`] stream.
//!
//! ## Diff summary
//!
//! Once both arms finish we run [`summarize_diff`] over the two
//! traces and stash the result on the wrapper before emitting
//! `CompareEvent::Complete`. The frontend displays the summary
//! inside the same view, so the renderer doesn't have to re-walk
//! the trace data.

use std::time::Instant;

use anyhow::Result;
use serde::Serialize;
use tokio::sync::mpsc;

use crate::executor::ToolExecutor;
use crate::llm::LlmAdapter;
use crate::tool_loop::ToolLoop;
use crate::trace::{CompareEvent, CompareSide, Step, StepDetails, Trace, TraceEvent};

/// All the inputs one arm of a comparison needs. Owns everything
/// (no lifetimes) so the executor can move the spec into a
/// `tokio::spawn`-ed task — `&Design` + `&[Turn]` borrowed references
/// would not survive `'static`.
#[derive(Clone)]
pub struct CompareArmSpec<A, E>
where
    A: LlmAdapter,
    E: ToolExecutor,
{
    pub design: crate::Design,
    pub adapter: A,
    pub executor: E,
    pub history: Vec<crate::trace::Turn>,
    pub user_input: String,
    pub max_steps: usize,
}

/// The final result one arm produces. Returned by `run_arm`; the
/// `run_compare` engine stitches two of these into a single
/// `CompareEvent::Complete` for the frontend.
#[derive(Debug, Clone)]
pub struct CompareArm {
    pub trace: Trace,
    pub elapsed_ms: u64,
}

/// Per-slot context token usage of the two arms.
///
/// The context window is assembled slot by slot, so "which slot ate
/// the budget" is answered by the slot's `token_estimate` against its
/// `budget`. Changing a budget and re-running shows up here as a
/// difference between the two arms.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SlotTokenUsage {
    pub id: String,
    /// Token estimate of the slot in the left arm.
    pub left_tokens: usize,
    /// Token estimate of the slot in the right arm.
    pub right_tokens: usize,
    /// Slot budget in the left arm.
    pub left_budget: usize,
    /// Slot budget in the right arm.
    pub right_budget: usize,
}

impl SlotTokenUsage {
    /// How many tokens the right arm saved (negative = it grew).
    pub fn token_delta(&self) -> i64 {
        self.right_tokens as i64 - self.left_tokens as i64
    }
}

/// Lightweight summary shown above the side-by-side trace view.
/// Useful for "did this change actually matter?" at a glance.
#[derive(Debug, Clone, Serialize)]
pub struct DiffSummary {
    /// Slot ids whose content differs between the two arms.
    pub changed_slots: Vec<String>,
    /// Final assistant text equal? `None` when only one side
    /// produced a final response (e.g. one arm crashed).
    pub final_response_identical: Option<bool>,
    /// (left tokens, right tokens).
    pub total_tokens: (u32, u32),
    /// (left llm tokens, right llm tokens).
    pub llm_total_tokens: (u64, u64),
    /// (left step count, right step count).
    pub step_count: (usize, usize),
    /// Did the LLM make tool calls on each side?
    pub had_tool_calls: (bool, bool),
    /// (left, right) — provider-reported prompt tokens summed over the
    /// steps of each arm.
    pub prompt_tokens: (u64, u64),
    /// (left, right) — provider-reported completion tokens summed over
    /// the steps of each arm.
    pub completion_tokens: (u64, u64),
    /// Per-slot context token estimates and budgets, for both arms.
    pub slot_usage: Vec<SlotTokenUsage>,
}

impl DiffSummary {
    /// Compute the summary. Cheap: O(slots + steps).
    pub fn compute(left: &Trace, right: &Trace) -> Self {
        let left_slots: std::collections::HashMap<&str, &str> = left
            .slots
            .iter()
            .map(|s| (s.id.as_str(), s.content.as_str()))
            .collect();
        let right_slots: std::collections::HashMap<&str, &str> = right
            .slots
            .iter()
            .map(|s| (s.id.as_str(), s.content.as_str()))
            .collect();

        let mut all_ids: Vec<&str> = left_slots
            .keys()
            .copied()
            .chain(right_slots.keys().copied())
            .collect();
        all_ids.sort();
        all_ids.dedup();
        let changed_slots: Vec<String> = all_ids
            .into_iter()
            .filter(|id| left_slots.get(id).copied() != right_slots.get(id).copied())
            .map(|s| s.to_string())
            .collect();

        let left_resp = final_response(left);
        let right_resp = final_response(right);
        let final_response_identical = match (left_resp, right_resp) {
            (Some(l), Some(r)) => Some(l == r),
            (None, None) => Some(true),
            _ => None,
        };

        let total_tokens = (left.total_tokens as u32, right.total_tokens as u32);
        let llm_total_tokens = (left.llm_total_tokens, right.llm_total_tokens);
        let step_count = (left.steps.len(), right.steps.len());
        let had_tool_calls = (
            !left_tool_calls(left).is_empty(),
            !left_tool_calls(right).is_empty(),
        );
        let prompt_tokens = (sum_prompt_tokens(left), sum_prompt_tokens(right));
        let completion_tokens = (sum_completion_tokens(left), sum_completion_tokens(right));
        let slot_usage = slot_token_usage(left, right);

        Self {
            changed_slots,
            final_response_identical,
            total_tokens,
            llm_total_tokens,
            step_count,
            had_tool_calls,
            prompt_tokens,
            completion_tokens,
            slot_usage,
        }
    }
}

/// Sum the provider-reported prompt tokens over a trace's steps.
fn sum_prompt_tokens(t: &Trace) -> u64 {
    t.steps
        .iter()
        .filter_map(|s| s.prompt_tokens)
        .map(|v| v as u64)
        .sum()
}

/// Sum the provider-reported completion tokens over a trace's steps.
fn sum_completion_tokens(t: &Trace) -> u64 {
    t.steps
        .iter()
        .filter_map(|s| s.completion_tokens)
        .map(|v| v as u64)
        .sum()
}

/// Look up a slot by id.
fn find_slot<'a>(
    t: &'a Trace,
    id: &str,
) -> Option<&'a crate::trace::AssembledSlot> {
    t.slots.iter().find(|s| s.id == id)
}

/// Per-slot token estimate + budget for both arms, sorted by slot id.
fn slot_token_usage(left: &Trace, right: &Trace) -> Vec<SlotTokenUsage> {    let mut ids: Vec<&str> = left
        .slots
        .iter()
        .map(|s| s.id.as_str())
        .chain(right.slots.iter().map(|s| s.id.as_str()))
        .collect();
    ids.sort();
    ids.dedup();

    let find = find_slot;
    ids.into_iter()
        .map(|id| {
            let l = find(left, id);
            let r = find(right, id);
            SlotTokenUsage {
                id: id.to_string(),
                left_tokens: l.map(|s| s.token_estimate).unwrap_or(0),
                right_tokens: r.map(|s| s.token_estimate).unwrap_or(0),
                left_budget: l.map(|s| s.budget).unwrap_or(0),
                right_budget: r.map(|s| s.budget).unwrap_or(0),
            }
        })
        .collect()
}

fn final_response(t: &Trace) -> Option<String> {
    for s in t.steps.iter().rev() {
        if let Some(StepDetails::ModelSynthesis { content, .. }) = &s.details {
            return Some(content.clone());
        }
    }
    None
}

fn left_tool_calls(t: &Trace) -> Vec<&Step> {
    t.steps
        .iter()
        .filter(|s| matches!(&s.details, Some(StepDetails::ModelDecision { .. })))
        .collect()
}

/// Run two designs (or two configs of the same design) against the
/// same user input in parallel. The `on_event` callback receives one
/// [`CompareEvent`] per update from either arm.
///
/// Each arm emits `CompareEvent::Update { side, event: TraceEvent }`
/// for every trace event the loop generates. After both arms finish
/// (i.e. each emitted its own `TraceEvent::Complete`), this function
/// emits one final `CompareEvent::Complete { left, right,
/// elapsed_ms }` carrying both final `Trace`s for the side-by-side
/// view.
///
/// `a_args` and `b_args` must each carry:
/// - `design: &Design`,
/// - `adapter: A`,
/// - `executor: E`,
/// - `history: &[Turn]`,
/// - `user_input: &str`,
/// - `max_steps: usize`.
///
/// `A` and `E` can be the same type across arms, or different
/// (e.g. mock on left + real HTTP on right). The design can also
/// be the SAME `Design` if the caller wants to compare model
/// variants on the same prompt.
pub async fn run_compare<A, E, F>(
    a_args: CompareArmSpec<A, E>,
    b_args: CompareArmSpec<A, E>,
    on_event: F,
) -> Result<()>
where
    A: LlmAdapter + Send + 'static,
    E: ToolExecutor + Send + 'static,
    F: FnMut(CompareEvent) + Send + 'static,
{
    // Channel: each arm pushes CompareEvents to a single shared
    // unbounded channel; one draining task forwards into the user's
    // callback. Single producer/consumer for the channel means we
    // don't need any locking and the callback can stay `FnMut` (not
    // `Sync`).
    let (tx, mut rx) = mpsc::unbounded_channel::<CompareEvent>();

    // Spawn the drainer first so it starts consuming immediately.
    // We move `on_event` into the drainer task — that means the
    // outer scope can no longer call it. To fire the post-diff
    // `Complete` event we route it through the channel too (via
    // `tx`), then drop our last sender to close the channel and
    // exit the drainer.
    let on_event_cell = std::sync::Arc::new(std::sync::Mutex::new(on_event));
    let on_event_cell_drain = on_event_cell.clone();

    // Spawn the drainer. Forwards events from rx into the user's
    // on_event via Arc<Mutex<F>>. Using Arc<Mutex<>> lets us keep a
    // reference outside the spawn and call it again after the
    // arms complete (for the final `Complete` event).
    let drainer = tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            let mut f = on_event_cell_drain.lock().unwrap();
            f(event);
        }
    });

    // Spawn both arms. Each clones the sender; the original tx is
    // kept in this scope so we can send the post-diff Complete
    // event ourselves without round-tripping through the drainer.
    let tx_a = tx.clone();
    let left_task = tokio::spawn(async move {
        run_arm(a_args, CompareSide::Left, tx_a).await
    });
    let tx_b = tx.clone();
    let right_task = tokio::spawn(async move {
        run_arm(b_args, CompareSide::Right, tx_b).await
    });

    // Wait for both arms. If either fails, surface the error; we
    // emit a single Error event before returning so the UI knows
    // the comparison aborted.
    let (left_arm, right_arm) = match tokio::try_join!(left_task, right_task) {
        Ok((l, r)) => (l?, r?),
        Err(join_err) => {
            let _ = tx.send(CompareEvent::Error {
                side: None,
                message: format!("compare task panicked: {join_err}"),
            });
            drop(tx);
            let _ = drainer.await;
            return Err(anyhow::anyhow!("compare arm task panicked"));
        }
    };

    // Emit the post-diff `Complete` event through the channel. The
    // drainer's Arc<Mutex<F>> then immediately calls the user's
    // callback with it. Then we drop our sender so the channel
    // closes and the drainer finishes.
    let _ = tx.send(CompareEvent::Complete {
        left: Box::new(left_arm.trace),
        right: Box::new(right_arm.trace),
        left_elapsed_ms: left_arm.elapsed_ms,
        right_elapsed_ms: right_arm.elapsed_ms,
    });
    drop(tx);
    let _ = drainer.await;

    Ok(())
}

// (No internal spec — the owned `CompareArmSpec` above is what
// `run_arm` and `run_compare` consume.)

async fn run_arm<A, E>(
    spec: CompareArmSpec<A, E>,
    side: CompareSide,
    tx: mpsc::UnboundedSender<CompareEvent>,
) -> Result<CompareArm>
where
    A: LlmAdapter,
    E: ToolExecutor,
{
    let started = Instant::now();
    let estimator: Box<dyn crate::assembler::TokenEstimator + Send + Sync> =
        match std::panic::catch_unwind(|| {
            crate::TiktokenEstimator::for_model(&spec.design.model)
        }) {
            Ok(est) => Box::new(est),
            Err(_) => Box::new(crate::assembler::CharEstimator),
        };
    let driver = ToolLoop::with_estimator(
        spec.adapter,
        spec.executor,
        spec.design.clone(),
        estimator,
    )
    .with_max_steps(spec.max_steps);

    let mut final_trace: Option<Trace> = None;

    let _result = driver
        .run_streaming(&spec.history, &spec.user_input, |evt| {
            // Forward every TraceEvent wrapped with our side tag.
            let _ = tx.send(CompareEvent::Update {
                side,
                event: evt.clone(),
            });
            // Capture the final Trace when Complete arrives. This
            // is the canonical place to read it; if Complete never
            // fires the loop likely returned an error, which we
            // surface via the `?` chain below.
            if let TraceEvent::Complete { trace, .. } = &evt {
                final_trace = Some(trace.clone());
            }
        })
        .await?;

    let trace = final_trace.ok_or_else(|| {
        anyhow::anyhow!(
            "compare arm {:?} returned without emitting a Complete event",
            side
        )
    })?;
    Ok(CompareArm {
        trace,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_trace() -> Trace {
        Trace {
            design: "test".to_string(),
            model: "m".to_string(),
            turn_number: 1,
            timestamp: "2026-06-29T00:00:00Z".to_string(),
            user_input: "hi".to_string(),
            slots: vec![],
            steps: vec![],
            total_tokens: 0,
            llm_total_tokens: 0,
            context_window: 0,
            utilization: 0.0,
            warnings: vec![],
        }
    }

    #[test]
    fn diff_summary_identical_traces_reports_no_changes() {
        let t = empty_trace();
        let s = DiffSummary::compute(&t, &t);
        assert!(s.changed_slots.is_empty());
        assert_eq!(s.final_response_identical, Some(true));
    }

    #[test]
    fn diff_summary_different_token_counts() {
        let mut left = empty_trace();
        let mut right = empty_trace();
        left.total_tokens = 100;
        right.total_tokens = 200;
        let s = DiffSummary::compute(&left, &right);
        assert_eq!(s.total_tokens, (100, 200));
    }

    #[test]
    fn diff_summary_different_step_counts() {
        let mut left = empty_trace();
        let mut right = empty_trace();
        // Pad left.steps / right.steps with dummy entries.
        left.steps = vec![];
        right.steps = vec![];
        let s = DiffSummary::compute(&left, &right);
        assert_eq!(s.step_count, (0, 0));

        // Now make right longer.
        right.steps.push(crate::trace::Step {
            step_index: 1,
            kind: crate::trace::StepKind::ModelDecision,
            timestamp: "t".into(),
            latency_ms: 0,
            prompt_tokens: None,
            completion_tokens: None,
            total_tokens: None,
            input_tokens: None,
            reasoning_tokens: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
            details: Some(crate::trace::StepDetails::ModelDecision {
                messages_count: 0,
                tool_calls_count: 1,
                finish_reason: Some("tool_calls".to_string()),
            }),
        });
        let s = DiffSummary::compute(&left, &right);
        assert_eq!(s.step_count, (0, 1));
        assert_eq!(s.had_tool_calls, (false, true));
    }
}
