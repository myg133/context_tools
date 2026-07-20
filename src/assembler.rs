//! The assembler — turns a `Design` + runtime inputs into an ordered
//! `Trace`.
//!
//! Pipeline:
//!
//! 1. **Order** slots by `Position` (anchor → after/dynamic → last).
//! 2. **Resolve** each slot's raw content from its source
//!    (static content / user input / past turns / tool outputs).
//! 3. **Apply** each slot's overflow strategy on the resolved content.
//! 4. **Estimate** tokens and roll up totals.
//! 5. **Surface** warnings (budget overflows, strategy stubs).
//!
//! Pure logic, no I/O. Replayable: given the same inputs, the output is
//! byte-identical aside from the timestamp field.

use std::collections::HashMap;

use crate::trace::{AssembledSlot, SlotSource, Trace, Turn};
use crate::types::{Design, Position, Slot, SlotKind, Strategy, ToolSpec};

/// Pluggable token estimator. The MVP uses [`CharEstimator`] (rough
/// `chars / 3` heuristic); a future iteration can plug in tiktoken-rs
/// or the Anthropic tokenizer for exact counts.
pub trait TokenEstimator {
    fn estimate(&self, text: &str) -> usize;
}

/// Rough character-based estimator: ~3 chars per token.
/// Suitable for MVP and unit tests; replace with a real tokenizer
/// (tiktoken-rs for OpenAI, a tokenizer crate for Anthropic) before
/// relying on budget enforcement in production.
pub struct CharEstimator;

impl TokenEstimator for CharEstimator {
    fn estimate(&self, text: &str) -> usize {
        if text.is_empty() {
            return 0;
        }
        // ceil(chars / 3) without floating-point
        (text.chars().count() + 2) / 3
    }
}

/// Resolve one turn's worth of context from the design + runtime state.
///
/// - `history`: past user→assistant turns (in order).
/// - `user_input`: the current turn's user message.
/// - `tool_outputs`: pre-filled tool results, keyed by tool name. In the
///   MVP there is no real tool execution yet; this lets tests inject
///   canned outputs to exercise the trace shape. Once the executor
///   lands, this map is populated by the tool loop between steps.
pub fn assemble(
    design: &Design,
    history: &[Turn],
    user_input: &str,
    tool_outputs: &HashMap<String, String>,
    estimator: &dyn TokenEstimator,
) -> Trace {
    let timestamp = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);

    let ordered = order_slots(&design.slots);
    let ctx = ResolveCtx {
        history,
        user_input,
        tool_outputs,
    };

    let mut warnings: Vec<String> = Vec::new();
    let mut total_tokens = 0usize;

    let slots: Vec<AssembledSlot> = ordered
        .iter()
        .enumerate()
        .map(|(idx, slot)| {
            let assembled = resolve_slot(slot, idx, &ctx, estimator);
            total_tokens = total_tokens.saturating_add(assembled.token_estimate);

            if assembled.token_estimate > assembled.budget {
                warnings.push(format!(
                    "slot '{}' over budget: {} > {} tokens",
                    assembled.id, assembled.token_estimate, assembled.budget
                ));
            }

            assembled
        })
        .collect();

    let utilization = if design.context_window > 0 {
        (total_tokens as f32 / design.context_window as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };

    Trace {
        design: design.name.clone(),
        model: design.model.clone(),
        turn_number: history.len() + 1,
        timestamp,
        user_input: user_input.to_string(),
        slots,
        steps: Vec::new(),
        total_tokens,
        llm_total_tokens: 0,
        context_window: design.context_window,
        utilization,
        warnings,
    }
}

// ============================================================================
// Internals
// ============================================================================

struct ResolveCtx<'a> {
    history: &'a [Turn],
    user_input: &'a str,
    tool_outputs: &'a HashMap<String, String>,
}

/// Resolve one slot: get raw content + provenance, then apply the
/// slot's overflow strategy. This is the single chokepoint where
/// strategy is applied — every slot kind goes through it.
fn resolve_slot(
    slot: &Slot,
    position_index: usize,
    ctx: &ResolveCtx,
    estimator: &dyn TokenEstimator,
) -> AssembledSlot {
    // 1. Get raw content + source. Kind-specific.
    let (raw_content, source, mut notes) = match slot.kind {
        SlotKind::Rules | SlotKind::Skills => (
            slot.content.clone().unwrap_or_default(),
            SlotSource::Static,
            Vec::new(),
        ),
        SlotKind::Tools => (format_tools(&slot.tools), SlotSource::Static, Vec::new()),
        SlotKind::HttpApi => resolve_http_api_raw(slot, ctx),
        SlotKind::History => resolve_history_raw(slot, ctx, estimator),
        SlotKind::User => (
            ctx.user_input.to_string(),
            SlotSource::UserInput,
            Vec::new(),
        ),
    };

    // 2. Apply overflow strategy uniformly.
    let (final_content, strategy_label, mut strat_notes) =
        apply_overflow_strategy(&raw_content, slot, estimator);
    notes.append(&mut strat_notes);

    // 3. Estimate tokens on the final content.
    let token_estimate = estimator.estimate(&final_content);

    AssembledSlot {
        id: slot.id.clone(),
        kind: slot.kind,
        position_index,
        content: final_content,
        token_estimate,
        budget: slot.budget,
        strategy_applied: strategy_label,
        source,
        notes,
    }
}

// ----------------------------------------------------------------------------
// Per-kind raw resolvers (no strategy applied yet)
// ----------------------------------------------------------------------------

fn resolve_http_api_raw(slot: &Slot, ctx: &ResolveCtx) -> (String, SlotSource, Vec<String>) {
    let mut content = String::new();
    let mut primary_tool: Option<String> = None;
    let mut first = true;
    let mut missing: Vec<&String> = Vec::new();

    for tool_name in &slot.writing_tools {
        match ctx.tool_outputs.get(tool_name) {
            Some(output) => {
                if primary_tool.is_none() {
                    primary_tool = Some(tool_name.clone());
                }
                if !first {
                    content.push_str("\n\n");
                }
                content.push_str(&format!("[{}]\n{}", tool_name, output));
                first = false;
            }
            None => missing.push(tool_name),
        }
    }

    let source = match &primary_tool {
        Some(name) => SlotSource::ToolOutput { tool_name: name.clone() },
        None => SlotSource::Static, // no outputs yet
    };

    let mut notes = Vec::new();
    if !missing.is_empty() {
        notes.push(format!(
            "waiting on {} tool(s) that have not produced output yet",
            missing.len()
        ));
    }

    (content, source, notes)
}

fn resolve_history_raw(
    slot: &Slot,
    ctx: &ResolveCtx,
    _estimator: &dyn TokenEstimator,
) -> (String, SlotSource, Vec<String>) {
    // History-specific stage 1: filter turns via the strategy.
    let (kept_turns, notes) = filter_history_turns(ctx.history, slot);
    let content = format_history(&kept_turns);
    let source = SlotSource::History {
        turn_count: kept_turns.len(),
    };
    (content, source, notes)
}

// ----------------------------------------------------------------------------
// Strategies
// ----------------------------------------------------------------------------

/// Filter the turn list via a history-level strategy (today: rolling;
/// summary is a stub). Other strategies pass through untouched here —
/// they apply to the resulting text in [`apply_overflow_strategy`].
fn filter_history_turns(history: &[Turn], slot: &Slot) -> (Vec<Turn>, Vec<String>) {
    let mut notes = Vec::new();

    let Some(strategy) = &slot.strategy else {
        return (history.to_vec(), notes);
    };

    match strategy {
        Strategy::Rolling { n } => {
            let start = history.len().saturating_sub(*n);
            let kept: Vec<Turn> = history[start..].to_vec();
            if kept.len() < history.len() {
                notes.push(format!(
                    "rolling dropped {} older turn(s), kept last {}",
                    history.len() - kept.len(),
                    kept.len()
                ));
            }
            (kept, notes)
        }
        Strategy::Summary => {
            notes.push(
                "summary strategy stub: keeping all turns; LLM compression not yet implemented"
                    .to_string(),
            );
            (history.to_vec(), notes)
        }
        Strategy::Priority | Strategy::Fixed { .. } => (history.to_vec(), notes),
    }
}

/// Apply a text-level overflow strategy to the resolved content.
/// Returns the final content, a display label, and any per-slot notes.
fn apply_overflow_strategy(
    content: &str,
    slot: &Slot,
    estimator: &dyn TokenEstimator,
) -> (String, Option<String>, Vec<String>) {
    let tokens = estimator.estimate(content);

    if tokens <= slot.budget {
        return (content.to_string(), None, vec![]);
    }

    let Some(strategy) = &slot.strategy else {
        return (
            content.to_string(),
            None,
            vec![format!(
                "over budget ({} > {}), no strategy → kept as-is",
                tokens, slot.budget
            )],
        );
    };

    match strategy {
        Strategy::Fixed { elasticity } => {
            let max = slot.budget + slot.budget * *elasticity as usize / 100;
            let max = max.max(slot.budget + 1); // ensure some headroom
            if tokens <= max {
                let note = format!(
                    "over target ({} > {}) but within elastic ±{}% (max {})",
                    tokens, slot.budget, elasticity, max
                );
                (
                    content.to_string(),
                    Some(format!("fixed ±{}%", elasticity)),
                    vec![note],
                )
            } else {
                let truncated = truncate_to_tokens(content, max, estimator);
                let note = format!(
                    "truncated {} → ~{} tokens (elastic ±{}% exceeded)",
                    tokens,
                    estimator.estimate(&truncated),
                    elasticity
                );
                (
                    truncated,
                    Some(format!("fixed ±{}%", elasticity)),
                    vec![note],
                )
            }
        }
        Strategy::Rolling { n } => {
            // Rolling already filtered turns; if text still over, truncate.
            let truncated = truncate_to_tokens(content, slot.budget, estimator);
            let note = format!(
                "rolling (n={}) text still over budget after turn filter → truncated to {} tokens",
                n, slot.budget
            );
            (
                truncated,
                Some(format!("rolling n={}", n)),
                vec![note],
            )
        }
        Strategy::Priority => {
            let truncated = truncate_to_tokens(content, slot.budget, estimator);
            let note = "priority strategy stub: truncated to budget".to_string();
            (
                truncated,
                Some("priority (stub: truncate)".to_string()),
                vec![note],
            )
        }
        Strategy::Summary => {
            let truncated = truncate_to_tokens(content, slot.budget, estimator);
            let note = "summary strategy stub: truncated to budget".to_string();
            (
                truncated,
                Some("summary (stub: truncate)".to_string()),
                vec![note],
            )
        }
    }
}

/// Greedy character-based truncation that targets `max_tokens`.
/// Appends `...` to make truncation visible in traces.
fn truncate_to_tokens(
    content: &str,
    max_tokens: usize,
    _estimator: &dyn TokenEstimator,
) -> String {
    // The estimator is `chars / 3`, so inverse is `tokens * 3`.
    let max_chars = max_tokens.saturating_mul(3);
    if content.chars().count() <= max_chars {
        return content.to_string();
    }
    let keep = max_chars.saturating_sub(3);
    let mut out: String = content.chars().take(keep).collect();
    out.push_str("...");
    out
}

// ----------------------------------------------------------------------------
// Position ordering
// ----------------------------------------------------------------------------

/// Three-pass stable sort: anchor → after/dynamic → last.
/// Within each group, original array order is preserved.
fn order_slots(slots: &[Slot]) -> Vec<&Slot> {
    let mut anchors = Vec::new();
    let mut middles = Vec::new();
    let mut lasts = Vec::new();
    for s in slots {
        match s.position {
            Position::Anchor => anchors.push(s),
            Position::After | Position::Dynamic => middles.push(s),
            Position::Last => lasts.push(s),
        }
    }
    anchors.extend(middles);
    anchors.extend(lasts);
    anchors
}

// ----------------------------------------------------------------------------
// Formatters
// ----------------------------------------------------------------------------

fn format_tools(tools: &[ToolSpec]) -> String {
    let mut out = String::new();
    for (i, t) in tools.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let url = t.url.as_deref().unwrap_or("(inline)");
        out.push_str(&format!("[{}] {} {}", t.method, t.name, url));
        if let Some(auth) = &t.auth {
            out.push_str(&format!(" auth={}", auth));
        }
        if let Some(params) = &t.params {
            out.push_str(&format!(" params={}", params));
        }
    }
    out
}

fn format_history(turns: &[Turn]) -> String {
    let mut out = String::new();
    for (i, t) in turns.iter().enumerate() {
        if i > 0 {
            out.push_str("\n\n");
        }
        out.push_str(&format!("user: {}\nassistant: {}", t.user, t.assistant));
    }
    out
}