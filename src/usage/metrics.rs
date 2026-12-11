//! The metric set — pure token counters, nothing else.
//!
//! Every number here is a token count. There is no monetary field, no
//! unit-value table and no value-weighted "equivalent" counter: the
//! metric set is fixed to the six token classes, the two derived
//! counters and the cache hit ratio.

use serde::{Deserialize, Serialize};

/// Prompt tokens = input + cache_read + cache_write.
///
/// This is the denominator of the cache hit ratio.
pub fn prompt_tokens(input: u64, cache_read: u64, cache_write: u64) -> u64 {
    input.saturating_add(cache_read).saturating_add(cache_write)
}

/// Total tokens = prompt + output + reasoning.
///
/// ⚠ The provider's own `total_tokens` is **not** this number: the
/// OpenAI-style total excludes reasoning tokens.
pub fn total_tokens(prompt: u64, output: u64, reasoning: u64) -> u64 {
    prompt.saturating_add(output).saturating_add(reasoning)
}

/// Cache hit ratio = cache_read / prompt.
///
/// Returns `None` when the prompt is empty — "unknown" must not be
/// rendered as 0%.
pub fn cache_hit_ratio(cache_read: u64, prompt: u64) -> Option<f64> {
    if prompt == 0 {
        return None;
    }
    Some(cache_read as f64 / prompt as f64)
}

/// Token totals for a group of usage records.
///
/// Pure token metrics — the aggregate of a session, a day, a model or
/// an agent all use this same shape.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct TokenTotals {
    /// Number of LLM calls in the group.
    pub llm_calls: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// input + cache_read + cache_write.
    pub prompt_tokens: u64,
    /// prompt + output + reasoning.
    pub total_tokens: u64,
    /// cache_read / prompt. `None` when the prompt is empty.
    pub cache_hit_ratio: Option<f64>,
}

impl TokenTotals {
    /// Build the totals from the raw counters.
    pub fn new(
        llm_calls: u64,
        input_tokens: u64,
        output_tokens: u64,
        reasoning_tokens: u64,
        cache_read_tokens: u64,
        cache_write_tokens: u64,
    ) -> Self {
        let prompt_tokens = prompt_tokens(input_tokens, cache_read_tokens, cache_write_tokens);
        Self {
            llm_calls,
            input_tokens,
            output_tokens,
            reasoning_tokens,
            cache_read_tokens,
            cache_write_tokens,
            total_tokens: total_tokens(prompt_tokens, output_tokens, reasoning_tokens),
            prompt_tokens,
            cache_hit_ratio: cache_hit_ratio(cache_read_tokens, prompt_tokens),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derived_counters_follow_the_documented_formulas() {
        assert_eq!(prompt_tokens(200, 800, 0), 1000);
        assert_eq!(total_tokens(1000, 100, 20), 1120);
    }

    #[test]
    fn cache_hit_ratio_is_none_when_the_prompt_is_empty() {
        assert_eq!(cache_hit_ratio(0, 0), None);
        assert_eq!(cache_hit_ratio(800, 1000), Some(0.8));
    }

    #[test]
    fn totals_derive_prompt_total_and_ratio() {
        let t = TokenTotals::new(3, 200, 100, 20, 800, 0);
        assert_eq!(t.prompt_tokens, 1000);
        assert_eq!(t.total_tokens, 1120);
        assert_eq!(t.cache_hit_ratio, Some(0.8));
        assert_eq!(t.llm_calls, 3);
    }
}
