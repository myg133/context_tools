// Mirror of the Rust types. Hand-maintained — we don't import from
// the Rust crate directly because the frontend is a separate build.
// Keeping these in lockstep is intentional: when the Rust schema
// changes, this file is the first place to update (and ideally the
// only one, until we move to a codegen step).

export type SlotKind = "rules" | "skills" | "tools" | "http_api" | "history" | "user";

export type Position = "anchor" | "after" | "dynamic" | "last";

export interface StrategyFixed {
  kind: "fixed";
  elasticity: number;
}
export interface StrategyPriority {
  kind: "priority";
}
export interface StrategyRolling {
  kind: "rolling";
  n: number;
}
export interface StrategySummary {
  kind: "summary";
}
export type Strategy = StrategyFixed | StrategyPriority | StrategyRolling | StrategySummary;

export interface ToolSpec {
  name: string;
  method: string;
  url?: string;
  auth?: string;
  params?: any;
  output?: string;
}

export interface Slot {
  id: string;
  type: SlotKind;
  budget: number;
  strategy?: Strategy;
  position: Position;
  tools: ToolSpec[];
  content?: string;
  writing_tools: string[];
  timeout?: number;
  retry?: number;
  /// Internal stable identity for the Svelte `{#each}` keyed by this
  /// field. **Not serialized to YAML** — generated in memory on
  /// slot creation or load. Using `id` as the key would tear down
  /// the slot's DOM every time the user types in the name input
  /// (losing focus after each keystroke); `_uid` survives id changes
  /// and array reorders.
  _uid?: string;
}

export interface Design {
  name: string;
  model: string;
  context_window: number;
  slots: Slot[];
}

// Trace types
export interface SlotSourceStatic {
  kind: "static";
}
export interface SlotSourceUserInput {
  kind: "user_input";
}
export interface SlotSourceHistory {
  kind: "history";
  turn_count: number;
}
export interface SlotSourceToolOutput {
  kind: "tool_output";
  tool_name: string;
}
export type SlotSource = SlotSourceStatic | SlotSourceUserInput | SlotSourceHistory | SlotSourceToolOutput;

export interface AssembledSlot {
  id: string;
  type: SlotKind;
  position_index: number;
  content: string;
  token_estimate: number;
  budget: number;
  /// `skip_serializing_if = "Option::is_none"` on the Rust side —
  /// absent when no strategy ran on this slot.
  strategy_applied?: string;
  source: SlotSource;
  /// `skip_serializing_if = "Vec::is_empty"` — absent when there are
  /// no per-slot notes (overflow warnings, strategy stubs, etc).
  notes?: string[];
}

export type StepKind = "model_decision" | "tool_execution" | "model_synthesis";

/// One step in the tool loop.
///
/// IMPORTANT — Rust serializes `StepDetails` with `#[serde(flatten)]`,
/// so the variant-specific fields appear at the **top level** of the
/// JSON step, NOT inside a nested `details` object. The fields below
/// match exactly what `Trace` produces when serialized to JSON.
///
/// All fields except `step_index`, `kind`, `timestamp`, `latency_ms`
/// are optional — they're only present when the Rust side populated
/// them (and several use `skip_serializing_if`).
export interface Step {
  step_index: number;
  kind: StepKind;
  timestamp: string;
  latency_ms: number;
  prompt_tokens?: number;
  completion_tokens?: number;
  total_tokens?: number;
  /// Discriminator carried inline by `#[serde(tag = "details_kind")]`
  /// on the (now-flattened) `StepDetails`. One of `model_decision`,
  /// `tool_execution`, `model_synthesis`, or absent for traces
  /// produced by the assembler alone.
  details_kind?: StepKind;
  // model_decision fields
  messages_count?: number;
  tool_calls_count?: number;
  // shared with model_synthesis
  finish_reason?: string;
  // tool_execution fields
  tool_name?: string;
  arguments?: any;
  success?: boolean;
  content_preview?: string;
  error?: string;
  http_method?: string;
  http_url?: string;
  // model_synthesis fields
  content?: string;
}

export interface Trace {
  design: string;
  model: string;
  turn_number: number;
  timestamp: string;
  user_input: string;
  slots: AssembledSlot[];
  steps: Step[];
  total_tokens: number;
  llm_total_tokens: number;
  context_window: number;
  utilization: number;
  /// `skip_serializing_if = "Vec::is_empty"` — absent when no
  /// cross-slot warnings fired.
  warnings?: string[];
}

// Streaming TraceEvent — matches the Rust `TraceEvent` enum.
// Tagged via `type` (not `kind`) because serde-with-internal-tag
// and TS key collision with the variant's own `kind` field.
export type TraceEvent =
  | { type: "assembled"; slots: AssembledSlot[]; total_tokens: number; llm_total_tokens: number }
  | { type: "step_start"; step_index: number; kind: Step["kind"] }
  | { type: "step_chunk"; step_index: number; delta: string }
  | { type: "step_end"; step_index: number; step: Step }
  | { type: "complete"; trace: Trace; elapsed_ms: number }
  | { type: "error"; message: string; step_index?: number };

// Compare-mode events (v0.6.0).
export type CompareSide = "left" | "right";

export type CompareEvent =
  | { type: "update"; side: CompareSide; event: TraceEvent }
  | { type: "complete"; left: Trace; right: Trace; left_elapsed_ms: number; right_elapsed_ms: number }
  | { type: "error"; side: CompareSide | null; message: string };

// ---------------------------------------------------------------------------
// Token usage.
//
// Token metrics only — the usage model carries no monetary value of any
// kind, and a counter the source did not report arrives as `null` (which
// is *not* the same as 0).
// ---------------------------------------------------------------------------

/// Totals for a group of usage records.
export interface TokenTotals {
  llm_calls: number;
  input_tokens: number;
  output_tokens: number;
  reasoning_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  /** input + cache_read + cache_write */
  prompt_tokens: number;
  /** prompt + output + reasoning */
  total_tokens: number;
  /** cache_read / prompt — `null` when the prompt is empty. */
  cache_hit_ratio: number | null;
}

/// Usage of one session.
export interface SessionUsage {
  source: string;
  session_id: string;
  title?: string | null;
  agent_name?: string | null;
  llm_calls: number;
  input_tokens: number;
  output_tokens: number;
  reasoning_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  prompt_tokens: number;
  total_tokens: number;
  cache_hit_ratio: number | null;
  first_ts_ms: number;
  last_ts_ms: number;
}

/// One bucket of a dimension breakdown (a day, a model, an agent).
export interface DimensionUsage {
  key: string;
  totals: TokenTotals;
}

/// What one import did.
export interface ImportStats {
  scanned: number;
  inserted: number;
  skipped: number;
  sessions: number;
}

// ---------------------------------------------------------------------------
// Provider configuration (~/.ct/config.toml, REQ-003).
//
// The backend never sends a key value — only `api_key_masked`. A save
// therefore sends `{ mode: "keep" }` when the user did not touch the
// key field, and the backend copies the stored value verbatim.
// ---------------------------------------------------------------------------

export type ProviderKeyMode = "plain" | "env" | "none" | "conflict";

export interface ProviderView {
  name: string;
  base_url: string;
  default_model: string | null;
  models: string[];
  key_mode: ProviderKeyMode;
  /** Env var *name* (not a secret) when `key_mode === "env"`. */
  api_key_env: string | null;
  /** e.g. `sk-…abcd` — never the real key. */
  api_key_masked: string | null;
  has_api_key: boolean;
}

export interface ProviderConfigView {
  path: string;
  exists: boolean;
  default_provider: string | null;
  providers: ProviderView[];
}

export type ApiKeyInput =
  | { mode: "keep" }
  | { mode: "plain"; value: string }
  | { mode: "env"; variable: string }
  | { mode: "none" };

export interface ProviderDraft {
  name: string;
  base_url: string;
  default_model: string | null;
  models: string[];
  api_key: ApiKeyInput;
}

/// `GET {base_url}/models` outcome. Four distinguishable results —
/// `endpoint_unavailable` (404) is explicitly not a config error.
export type ConnectionProbe =
  | { result: "success"; model_count: number | null }
  | { result: "auth_failed"; status: number }
  | { result: "endpoint_unavailable"; status: number }
  | { result: "network_error"; message: string };