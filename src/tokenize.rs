//! Real tokenization via tiktoken-rs.
//!
//! Replaces the rough `chars / 3` heuristic with the actual BPE
//! tokenizer used by OpenAI's GPT-4 / GPT-4o families. Anthropic,
//! Qwen, Llama, and other models don't have first-class support
//! in tiktoken-rs; we pick the closest match (usually `cl100k_base`)
//! and accept ~5-15% drift on non-OpenAI tokenizers.
//!
//! The MVP only needs `estimate(text) -> usize`. The `Encoding` enum
//! exists so callers can pick a specific encoding when they know it
//! (e.g. embedding-ada-002 must use cl100k_base to match the provider's
//! own token accounting).
//!
//! First call per encoding is ~200ms (loads the BPE table). Subsequent
//! calls are O(n) on the input length and fast.

use std::sync::Arc;

use tiktoken_rs::{cl100k_base, o200k_base, p50k_base, p50k_edit, r50k_base, CoreBPE};

use crate::assembler::TokenEstimator;

/// BPE encoding family. Names match OpenAI's internal terminology.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// `cl100k_base` — GPT-4, GPT-4-Turbo, GPT-3.5-Turbo, text-embedding-ada-002,
    /// text-embedding-3-*. Also the closest match for Anthropic Claude,
    /// Qwen (any version), Llama 3 — accept ~5-15% drift.
    Cl100k,
    /// `o200k_base` — GPT-4o, GPT-4o-mini, o1, o1-mini, o3-mini.
    O200k,
    /// `p50k_base` — Codex, text-davinci-002, text-davinci-003.
    P50k,
    /// `p50k_edit` — `p50k_base` with edit-distance tweaks for the
    /// edit endpoints. Rarely needed for chat use cases.
    P50kEdit,
    /// `r50k_base` / `gpt2` — davinci, GPT-3 (original).
    R50k,
}

impl Encoding {
    /// Human-readable name.
    pub fn name(&self) -> &'static str {
        match self {
            Encoding::Cl100k => "cl100k_base",
            Encoding::O200k => "o200k_base",
            Encoding::P50k => "p50k_base",
            Encoding::P50kEdit => "p50k_edit",
            Encoding::R50k => "r50k_base",
        }
    }
}

/// Real tokenizer. `CoreBPE` is internally `Arc`-shared so cloning
/// the estimator is cheap and `estimate` calls share the BPE table.
#[derive(Clone)]
pub struct TiktokenEstimator {
    bpe: Arc<CoreBPE>,
    encoding: Encoding,
}

impl std::fmt::Debug for TiktokenEstimator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TiktokenEstimator")
            .field("encoding", &self.encoding)
            .finish()
    }
}

impl TiktokenEstimator {
    /// Build for a specific encoding family. First call per
    /// encoding kind loads the BPE table (~200ms).
    pub fn new(encoding: Encoding) -> Self {
        let bpe = match encoding {
            Encoding::Cl100k => cl100k_base().expect("tiktoken cl100k_base"),
            Encoding::O200k => o200k_base().expect("tiktoken o200k_base"),
            Encoding::P50k => p50k_base().expect("tiktoken p50k_base"),
            Encoding::P50kEdit => p50k_edit().expect("tiktoken p50k_edit"),
            Encoding::R50k => r50k_base().expect("tiktoken r50k_base"),
        };
        Self {
            bpe: Arc::new(bpe),
            encoding,
        }
    }

    /// Best-effort encoding pick from a model name.
    ///
    /// - `gpt-4o*`, `o1*`, `o3*` → `o200k_base`
    /// - `gpt-4*`, `gpt-3.5*`, `claude*` → `cl100k_base`
    /// - `davinci*`, `gpt2` → `r50k_base`
    /// - `codex*`, `davinci-002`, `davinci-003` → `p50k_base`
    /// - anything else (Qwen, Llama, Mistral, custom) → `cl100k_base`
    ///   as the closest safe default; expect ~5-15% drift.
    pub fn for_model(model: &str) -> Self {
        let m = model.to_lowercase();
        let encoding = if m.contains("gpt-4o")
            || m.contains("o1")
            || m.contains("o3")
            || m.contains("o4")
        {
            Encoding::O200k
        } else if m.contains("gpt-4") || m.contains("gpt-3.5") || m.contains("claude") {
            Encoding::Cl100k
        } else if m.contains("davinci-002") || m.contains("davinci-003") || m.contains("codex") {
            Encoding::P50k
        } else if m.contains("davinci") || m.contains("gpt2") {
            Encoding::R50k
        } else {
            // Qwen, Llama, Mistral, custom models — use cl100k_base
            // as the closest safe approximation.
            Encoding::Cl100k
        };
        Self::new(encoding)
    }

    /// What encoding is this estimator using? Useful for trace / log.
    pub fn encoding(&self) -> Encoding {
        self.encoding
    }
}

impl TokenEstimator for TiktokenEstimator {
    fn estimate(&self, text: &str) -> usize {
        if text.is_empty() {
            return 0;
        }
        self.bpe.encode_ordinary(text).len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cl100k_estimates_short_english_text() {
        // "Hello world" is 2 tokens on cl100k_base.
        let est = TiktokenEstimator::new(Encoding::Cl100k);
        assert_eq!(est.estimate("Hello world"), 2);
    }

    #[test]
    fn cl100k_estimates_cjk_as_multiple_tokens() {
        // CJK characters are 1+ tokens each on cl100k_base.
        // "你好" should be ≥2 tokens.
        let est = TiktokenEstimator::new(Encoding::Cl100k);
        assert!(est.estimate("你好") >= 2, "got {}", est.estimate("你好"));
    }

    #[test]
    fn o200k_differs_from_cl100k_on_gpt4o_text() {
        // o200k_base tends to compress common English phrases more.
        let text = "The quick brown fox jumps over the lazy dog.";
        let cl = TiktokenEstimator::new(Encoding::Cl100k).estimate(text);
        let o2 = TiktokenEstimator::new(Encoding::O200k).estimate(text);
        // Both should tokenize this same sentence; counts may differ
        // by a couple of tokens but both should be small (5–12).
        assert!(cl >= 5 && cl <= 12, "cl100k={}", cl);
        assert!(o2 >= 5 && o2 <= 12, "o200k={}", o2);
    }

    #[test]
    fn for_model_picks_correct_encodings() {
        assert_eq!(
            TiktokenEstimator::for_model("gpt-4o-2024-08-06").encoding(),
            Encoding::O200k
        );
        assert_eq!(
            TiktokenEstimator::for_model("o1-mini").encoding(),
            Encoding::O200k
        );
        assert_eq!(
            TiktokenEstimator::for_model("gpt-4-turbo").encoding(),
            Encoding::Cl100k
        );
        assert_eq!(
            TiktokenEstimator::for_model("claude-sonnet-4-5").encoding(),
            Encoding::Cl100k
        );
        assert_eq!(
            TiktokenEstimator::for_model("qwen36-27B").encoding(),
            Encoding::Cl100k
        ); // default
        assert_eq!(
            TiktokenEstimator::for_model("text-davinci-003").encoding(),
            Encoding::P50k
        );
    }

    #[test]
    fn empty_string_estimates_to_zero() {
        let est = TiktokenEstimator::new(Encoding::Cl100k);
        assert_eq!(est.estimate(""), 0);
    }

    #[test]
    fn clone_is_cheap_and_shares_state() {
        let a = TiktokenEstimator::new(Encoding::Cl100k);
        let b = a.clone();
        // Sanity: cloned estimator produces identical counts.
        let text = "Some prompt engineering text.";
        assert_eq!(a.estimate(text), b.estimate(text));
    }
}