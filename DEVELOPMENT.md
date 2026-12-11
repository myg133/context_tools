# Context Tools — Development Guide

> Status, conventions, and roadmap for the **Context Tools** project.
> A working note for both human contributors and Mavis sessions picking
> this up cold.

## 1. Status (v0.6.0, 2026-12-11)

**What ships:** A Rust runtime + a Tauri/Svelte desktop UI + a CLI.
End-to-end verified against a real OpenAI-compatible endpoint
(`https://ollama.apps.anspire.cn/v1`, model `qwen36-27B`).

| Module | Status | Notes |
|---|---|---|
| Design YAML schema + parse + validate | ✅ | `examples/weather-agent.yaml` |
| Assembler (slot ordering + content + overflow strategies + token estimate) | ✅ | Pure logic — 2 real strategies (`fixed` / `rolling`) + 2 stubs (`priority` / `summary`) |
| Trace data model (`Trace` + `steps[]`) | ✅ | Provider-agnostic JSON |
| OpenAI-compatible adapter (types + slot→message) | ✅ | Wire shape verified, HTTP wired |
| Tool executor (`MockExecutor` + `HttpExecutor` + auth from env) | ✅ | Real reqwest, async |
| Tool loop driver (`ToolLoop<A, E>`) | ✅ | max-steps guard, step recording |
| Real tokenization (tiktoken-rs) | ✅ | `cl100k_base` / `o200k_base` per model |
| SSE streaming (`src/llm/sse.rs`) | ✅ | v0.4.0 — fragmented bytes, CRLF, comments, `[DONE]` sentinel |
| Trace persistence (SQLite, `src/store.rs`) | ✅ | v0.3.0 — `~/.ct/runs.db`; list / get / delete |
| Multi-turn REPL (`src/multi_turn.rs`) | ✅ | v0.5.0 — conversations + turns persisted |
| Compare mode (A/B, `src/compare.rs`) | ✅ | v0.6.0 — parallel arms + diff summary |
| Token usage analysis (`src/usage/`) | ✅ | normalized model + MCode adapter (read-only) + SQL aggregation |
| `ct validate` / `ct trace` / `ct run` / `ct usage` CLI | ✅ | env vars for LLM config |
| Tauri 2 + Svelte 5 UI (Compose + Trace tabs) | ✅ | Standalone .exe + .msi + NSIS |
| Tauri ACL (dialog plugin permissions) | ✅ | `capabilities/default.json` |
| 111 integration + unit tests | ✅ | All green |

**Test counts** (run `cargo test` — 111 total):
- Lib unit: 45
- `tests/assembler.rs`: 11
- `tests/executor.rs`: 12
- `tests/loop.rs`: 7
- `tests/openai_compat.rs`: 12
- `tests/usage.rs`: 24

## 2. Architecture

```
context_tools/                          ← repository root (library + ct CLI)
├── Cargo.toml                          ← library + ct bin
├── src/
│   ├── lib.rs                          ← re-exports the public API
│   ├── main.rs                         ← `ct` CLI (validate / trace / run / usage)
│   ├── types.rs                        ← Design / Slot / Strategy / ToolSpec
│   ├── parser.rs                       ← YAML load + structural validation
│   ├── trace.rs                        ← Trace / AssembledSlot / Step / StepDetails
│   ├── assembler.rs                    ← assemble() + TokenEstimator trait + CharEstimator
│   ├── tokenize.rs                     ← TiktokenEstimator + Encoding + for_model()
│   ├── llm/
│   │   ├── mod.rs                      ← LlmAdapter trait
│   │   ├── types.rs                    ← ChatRequest / ChatResponse / Message / Tool / ToolCall
│   │   ├── openai_compat.rs            ← OpenAiAdapter (real reqwest) + slot→message translation
│   │   └── sse.rs                      ← custom SSE parser (stream_chat)
│   ├── executor/
│   │   ├── mod.rs                      ← ToolExecutor trait
│   │   ├── types.rs                    ← ToolInvocation / ToolResult
│   │   ├── auth.rs                     ← AuthResolver (api_key / bearer / none)
│   │   ├── mock.rs                     ← MockExecutor (canned responses)
│   │   └── http.rs                     ← HttpExecutor (build_request + async execute)
│   ├── tool_loop.rs                    ← ToolLoop<A, E> — model↔tools driver
│   ├── store.rs                        ← SQLite persistence (runs / conversations / turns)
│   ├── multi_turn.rs                   ← MultiTurnSession — REPL façade over Store + ToolLoop
│   ├── usage/                          ← token usage (normalized model + adapters + SQL aggregation)
│   │   ├── mod.rs                      ← UsageRecord / SessionRecord / UsageSource trait
│   │   ├── metrics.rs                  ← token counters + cache hit ratio
│   │   ├── mcode.rs                    ← MCode runtime SQLite adapter (read-only)
│   │   ├── self_runs.rs                ← this tool's own runs adapter
│   │   └── db.rs                       ← usage_records / imported_sessions + aggregations
│   └── compare.rs                      ← run_compare — A/B side-by-side + diff summary
├── examples/
│   ├── weather-agent.yaml              ← demo design
│   ├── bad-*.yaml                      ← negative-validation fixtures
│   └── canned-openai-*.json            ← trace parse fixtures
├── tests/                              ← integration tests
├── ui/                                 ← Tauri 2 + Svelte 5 desktop frontend
│   ├── package.json
│   ├── vite.config.ts
│   ├── src/                            ← Svelte components (App.svelte, ComposeView, TraceView, …)
│   └── src-tauri/                      ← Tauri Rust side
│       ├── Cargo.toml
│       ├── tauri.conf.json
│       ├── build.rs
│       ├── capabilities/
│       │   └── default.json            ← ACL — plugin permissions live here
│       ├── icons/
│       └── src/
│           ├── main.rs                 ← Tauri builder + plugin registration
│           └── commands.rs             ← #[tauri::command] surface (load_design, run_turn, …)
├── sketch.html                         ← v0.2 design sketch (HTML, visual reference only)
└── DEVELOPMENT.md                      ← this file
```

### Public API surface (`src/lib.rs` re-exports)
```rust
// Library
Design, Slot, SlotKind, Strategy, ToolSpec           // types
Position                                              // enum: anchor / after / dynamic / last
assemble, TokenEstimator, CharEstimator              // assembler
TiktokenEstimator, Encoding                          // tokenizer
load_design                                           // YAML → Design

// Trace
Trace, AssembledSlot, SlotSource, Step, StepDetails, StepKind, Turn

// LLM
LlmAdapter, OpenAiAdapter
ChatRequest, ChatResponse, Message, Role, Tool, ToolCall, ToolFunction, ToolCallFunction, Usage, Choice, ResponseMessage
messages_from_assembled, tools_from_slot,
assistant_with_tool_calls, tool_result_message

// Executor
ToolExecutor, MockExecutor, HttpExecutor, HttpRequest
ToolInvocation, ToolResult
AuthHeader, AuthResolver

// Loop
ToolLoop<A, E>, LoopResult, DEFAULT_MAX_STEPS

// Persistence (SQLite)
Store, RunRecord, ConversationSummary, TurnRecord, default_db_path
MultiTurnSession

// Compare (A/B)
run_compare, CompareArm, CompareArmSpec, DiffSummary
```

## 3. Tech Stack

| Layer | Choice | Why |
|---|---|---|
| Backend language | Rust 1.93 | Type safety, single-binary distribution, async |
| Async runtime | tokio (full) | De-facto standard |
| HTTP client | reqwest 0.12 (rustls-tls, json) | Cross-platform, no system OpenSSL dep |
| BPE tokenizer | tiktoken-rs 0.7 | Matches OpenAI token counts |
| YAML | serde_yml 0.0.12 | Maintained fork of serde_yaml |
| Config file | toml 0.9 | `~/.ct/config.toml` (providers + models); 0.8 is blocked by the desktop lock's `toml_datetime =0.6.3` pin |
| Time | chrono (clock + serde) | ISO 8601 timestamps in trace |
| CLI | clap 4 (derive) | Subcommand dispatch; `CT_*` env vars are resolved in `provider_config` (config file outranks env) |
| Errors | anyhow | MVP; move to thiserror if failure modes stabilize |
| Logging | tracing + tracing-subscriber (env-filter) | |
| Frontend | Svelte 5 (runes) + Vite + TypeScript | User-chosen |
| Desktop shell | Tauri 2 | Rust + WebView, single binary |
| Frontend ↔ backend | `@tauri-apps/api/core` `invoke()` | Type-safe commands |

## 4. Development Rules

### Naming
- **Rust modules**: snake_case. `loop` is a Rust keyword — never name a module `loop`. (Used `tool_loop.rs` after a build error taught us this.)
- **Modules stay small** (≤ ~300 lines). Split when responsibilities diverge.
- **Public types** are re-exported from `lib.rs` so downstream code can `use context_tools::Foo`.

### Design principles
- **Pure logic is pure.** Assembler, parser, strategies, message translation have no I/O — easy to test, easy to replay deterministically.
- **Real I/O is isolated** behind traits (`LlmAdapter`, `ToolExecutor`) so tests can substitute mocks.
- **Provider-agnostic where it matters.** Trace schema + slot types + message types are OpenAI-shaped but don't reference OpenAI types in their names. The OpenAI-specific code lives in `llm/openai_compat.rs`.
- **Deterministic strategies.** All overflow strategies produce the same output for the same input (modulo the LLM), so traces are replayable. Note the split: `fixed` and `rolling` are real implementations, while `priority` and `summary` are **stubs**. The stubs act at two different stages: `priority` is text-level (truncates the resolved content to the slot budget — trace label `"priority (stub: truncate)"`, note `"priority strategy stub: truncated to budget"`), while `summary` is history-level and keeps every turn, unconditionally recording the note `"summary strategy stub: keeping all turns; LLM compression not yet implemented"` on a `history` slot. When the assembled text then exceeds the budget, the text-level pass adds `"summary strategy stub: truncated to budget"` and the label `"summary (stub: truncate)"`. The text-level note and the `strategy_applied` label only appear when the resolved content actually exceeds the slot budget; a `history` slot keeps its history-level note even when it is well inside its budget. The demo design `examples/weather-agent.yaml` deliberately uses both stubs (the `persona` slot uses `priority`, the `conversation` slot uses `summary`); both are annotated inline in that file.
- **`async fn` in traits** is stable in Rust 1.75+. Use `impl Future + Send` returns, not `async_trait` crate.

How the stub strategies surface in a trace (`src/assembler.rs`):

| Slot kind | Strategy | History-level note | Text-level note | `strategy_applied` label |
|---|---|---|---|---|
| text slot (`rules` / `skills` / …) | `priority` | — | only when over budget: `priority strategy stub: truncated to budget` | only when over budget: `priority (stub: truncate)` |
| text slot | `summary` | — | only when over budget: `summary strategy stub: truncated to budget` | only when over budget: `summary (stub: truncate)` |
| `history` slot | `summary` | **always**: `summary strategy stub: keeping all turns; LLM compression not yet implemented` | only when over budget, added on top: `summary strategy stub: truncated to budget` | only when over budget: `summary (stub: truncate)` |

### Tooling
- **Tests live in `tests/`** for integration, `#[cfg(test)] mod tests` for unit.
- **API key handling**: see §5 — this is non-negotiable.
- **Logging**: use `tracing::info!` / `warn!` / `error!`. Never `println!` for runtime diagnostics — stdout may be JSON to a pipe.
- **Errors**: `anyhow::Result` everywhere in MVP. Per-module error enums when failure modes stabilize.

### Frontend (Svelte 5)
- **Runes mode** (`$state`, `$props`, `$derived`) is on. Don't mix with Svelte 4 stores.
- **Mirror Rust types in `src/lib/types.ts`** by hand. Update both sides in lockstep. (Future: codegen from serde-derived types.)
- **Always pair `{` literals with an expression wrapper**: `placeholder={'{"x": 1}'}` — Svelte will choke on `placeholder='{"x": 1}'` thinking `{` starts an expression.
- **API key input**: `<input type="password">`. Never display it. Never log it.

## 5. API Key Safety — CRITICAL

**The LLM API key must NEVER appear in:**
- Trace JSON output (`serde_json::to_string(trace)` is run on user data — verify no key is in there)
- Error messages (truncate body excerpts; never echo the Authorization header)
- Logs (`tracing::*!` calls — verify no `{api_key}` in any format string)
- The DOM (use `type="password"`; never `type="text"`)

**Enforcement already in place:**
- `OpenAiAdapter::Debug` prints `api_key: Some("<redacted>")` instead of the actual value
- HTTP errors include only `(status, elapsed_ms, body_excerpt_first_500_chars)` — no headers
- Bearer header is the only place the key is sent (over HTTPS)

**When adding features that touch the key:**
- Add a regression test that round-trips a `RunConfig` with a key and confirms no string of length ≥ 8 resembling a key appears in the serialized result.
- If you log the key by accident, the release build is compromised. Treat as a P0.

## 6. Roadmap

The user approved the following 5 features. **All 5 are done** — the notes
below record what each one shipped.

| # | Feature | Status | Recommended when | Depends on |
|---|---|---|---|---|
| 1 | Real tokenization (tiktoken-rs) | ✅ **Done (v0.2.0)** | — | — |
| 2 | SSE streaming responses | ✅ **Done (v0.4.0)** | — | New `LlmAdapter::stream_chat` + ToolLoop callback |
| 3 | Multi-turn driver (REPL mode) | ✅ **Done (v0.5.0)** | — | History persistence (#4 ✅) + streaming (#2 ✅) |
| 4 | Trace persistence (SQLite) + replay | ✅ **Done (v0.3.0)** | — | Foundation for #3 + history UI |
| 5 | Compare mode (A/B side-by-side + diff) | ✅ **Done (v0.6.0)** | — | Streaming (#2 ✅) + multi-turn storage (#3 ✅) |

### Recommended approach for each

**#4 SQLite persistence** ✅ Done (v0.3.0)
- New module `src/store.rs`
- `rusqlite` (sync, simple) over `sqlx` (requires offline metadata for sqlx-cli)
- Schema:
  ```sql
  CREATE TABLE runs (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      design_name TEXT,
      design_path TEXT,
      model TEXT,
      user_input TEXT,
      final_response TEXT,
      total_tokens INTEGER,
      llm_total_tokens INTEGER,
      timestamp TEXT,           -- ISO 8601 UTC
      trace_json TEXT           -- full Trace serialized
  );
  CREATE INDEX idx_runs_timestamp ON runs(timestamp DESC);
  ```
- Store location: `~/.ct/runs.db` (cross-platform, local-first)
- Connection wrapped in `Arc<Mutex<Connection>>` — `Connection` is `Send` but not `Sync`, so the `Mutex` is required for cross-thread sharing (Tauri command handlers run on Tokio tasks whose `Future` must be `Send`)
- Hook: `ToolLoop::with_store(store, design_path)` writer fires after each successful run; failures logged via `tracing::warn!` and never block the `LoopResult`
- UI: topbar "🕘 History N" button toggles a floating `HistoryPanel` (most-recent-first, click to load trace into the Trace view)
- Replay API: `#[tauri::command] list_runs(limit)`, `get_run(id)`, `delete_run(id)`
- 7 unit tests in `store.rs` (`open_creates_db_and_parent_dir`, `save_and_count_and_list_round_trip`, `migrate_is_idempotent`, `delete_run_removes_row`, `list_runs_respects_limit`, etc.)

**#2 SSE streaming** ✅ Done (v0.4.0)
- New trait method: `LlmAdapter::stream_chat(&ChatRequest) -> Pin<Box<dyn Stream<Item = Result<StreamDelta>> + Send>>`
  (`Pin<Box<dyn Stream>>` is needed because the inner body stream
  may not be `Unpin`; reqwest's `bytes_stream()` is `Unpin` already
  but third-party adapters might not be.)
- Custom SSE parser (`src/llm/sse.rs`) handles fragmented bytes,
  CRLF / LF endings, comments, unknown fields, and the `data: [DONE]`
  sentinel. Built on `async-stream::stream!` so the Stream type
  signature is uniform regardless of inner Unpinness.
- `OpenAiAdapter::stream_chat` sets `stream: true` on the request,
  spawns a task that pipes the response body via `mpsc::channel`
  into the SSE parser.
- `ToolLoop::run_streaming(history, user_input, sink: FnMut(TraceEvent) + Send)`
  drives the loop the same way `run()` does but emits `TraceEvent`s
  incrementally: `Assembled` → `StepStart` → (multiple `StepChunk`
  per synthesis call) → `StepEnd` → `Complete`. Errors surface as
  `TraceEvent::Error` with the failing step index.
- New Tauri command `run_turn_stream(config, on_event: Channel<TraceEvent>)`
  forwards each event to the frontend via the Tauri Channel API.
- Frontend: `App.svelte` builds a `Channel<TraceEvent>` once per
  click; the `onmessage` handler patches `streamingTrace` (a local
  mirror of `Trace`) and `streamingContent` (accumulated deltas).
  `TraceView` renders the synthesis step's content as the live
  accumulated text with a blinking cursor + soft pulse animation
  while streaming.
- 9 SSE unit tests covering: 3-chunks-then-done, fragmented bytes,
  comments + unknown fields, CRLF, malformed JSON, empty `data:`
  lines, mid-payload chunk splits, done-sentinel-does-not-stop-parsing,
  done-sentinel-at-eof-without-trailing-newline.
- 2 new loop integration tests verifying the `TraceEvent` sequence
  for both a single-chunk canned adapter and a two-chunk adapter.
- Tool-call streaming NOT yet streamed inline (MVP only streams
  the final synthesis text). If the model returns tool_calls, we
  still fold them silently and continue the loop. Same model step
  pattern as the non-streaming path. Future: stream tool_call
  deltas too.

**#3 Multi-turn driver** ✅ Done (v0.5.0)
- New `src/multi_turn.rs` exporting `MultiTurnSession` — a thin
  façade over `Store` + the existing `ToolLoop`. API:
  - `MultiTurnSession::open(store, conversation_id) -> Option<Self>`
  - `MultiTurnSession::create(store, design_path, title, model) -> Self`
  - `MultiTurnSession::load_history() -> Vec<Turn>` — rehydrates
    prior turns into the shape `ToolLoop` expects.
  - `append_user_turn(content, turn_index) -> i64`
  - `append_assistant_turn(content, user_turn_index, trace_json) -> i64`
  - `send_user_turn(...)` — combined flow that persists the user
    row, runs the loop with a streaming sink, and persists the
    assistant row + Trace JSON when done.
- Two new SQLite tables (`conversations` + `turns`) added inside
  the same `~/.ct/runs.db` schema. `ON DELETE CASCADE` so deleting
  a conversation automatically removes its turns (verified in
  `delete_conversation_removes_turns_via_cascade` test).
- Conversation listing is indexed `(design_path, updated_at DESC)`
  for cheap sidebar re-sort after each turn.
- Tauri commands:
  - `list_conversations(design_path, limit)`
  - `create_conversation(design_path, title, model)`
  - `delete_conversation(id)`
  - `rename_conversation(id, title)`
  - `get_conversation_turns(id)` — pulls all turns for rehydration
  - `send_message_stream(args, on_event: Channel<TraceEvent>)` —
    the multi-turn equivalent of `run_turn_stream`; persists the
    user row up front, runs the loop with the streaming sink,
    persists the assistant row + Trace JSON when Complete arrives.
- Frontend:
  - New `ChatView.svelte` — left sidebar of conversations per
    design (auto-selects the most recent), thread with user /
    assistant bubbles, "🧠 View trace" link on each assistant
    reply that jumps to the TraceView.
  - Optimistic UI: the user bubble + a placeholder assistant bubble
    appear immediately; streaming chunks fill the placeholder
    inline.
  - Continue editing the assistant content — no auto-save to
    conversation until Complete fires, so a mid-stream failure
    drops the optimistic bubbles cleanly.
  - Conversations persist across app restarts via SQLite; the
    sidebar refreshes its `updated_at` ordering after every
    completed turn.
- 4 unit tests in `multi_turn.rs`: create+reopen, list ordering,
  turn pair rehydration, cascade delete.

**#5 Compare mode** ✅ Done (v0.6.0)
- New `src/compare.rs` module with `run_compare()` engine. Both
  arms run in parallel via `tokio::spawn` + `try_join!`. Events
  flow through a `tokio::sync::mpsc::unbounded_channel` to keep the
  user's callback non-`Sync` (still `FnMut + Send + 'static`).
- `CompareArmSpec` owns everything (design + adapter + executor +
  history + user input) so it can cross `tokio::spawn`'s `'static`
  boundary without lifetime gymnastics.
- `DiffSummary` does a cheap O(slots + steps) diff: changed slots,
  total tokens, llm tokens, step count, final response equality,
  elapsed ms.
- `CompareEvent` enum: `Update { side, event: TraceEvent }` for
  each per-arm streaming update, `Complete { left, right, ... }`
  with both final traces for the side-by-side summary, `Error`
  if either arm fails.
- Custom `CompareExecutor` enum in Tauri commands — needed because
  `ToolExecutor` uses Rust's stable `async fn` (not `async_trait`)
  and is therefore not dyn-compatible, so `Box<dyn ToolExecutor>`
  won't compile. The enum wraps `MockExecutor` / `HttpExecutor`
  and forwards `execute` calls.
- Tauri: `run_compare_stream(args, on_event: Channel<CompareEvent>)`
  — owns the dual arm wiring; forwards CompareEvents via the
  Tauri Channel.
- Frontend: new `CompareView.svelte` with:
  - Configuration bar: left + right design path + model, plus a
    user input box and a "▶ Compare" button.
  - Two side-by-side panes, each with the per-arm trace rendering
    (assembled slots header + step timeline); streaming per-arm
    state mirrors the TraceView typewriter.
  - Footer summary card: side-by-side stats, changed-slot count,
    final-response identical/differs badge, elapsed times.
- 3 unit tests in `compare.rs`: identical-trace diff, different
  token counts, different step counts / tool-call detection.

**All 5 roadmap features complete.** The product now has: YAML
designer, schema-validated assembly (2 real strategies + 2 stubs),
real tokenizer, streaming LLM + typewriter trace view, persistent
SQLite history, multi-turn REPL with persistence, and A/B compare
mode with diff summary. v0.6.0.

## 7. Known Issues / Gotchas

These bit us during development. Document them so they don't bite again.

1. **Rust keyword `loop`** — `pub mod loop;` fails. Use `r#loop` or rename to `tool_loop` / `driver` / `runtime`. **Chosen name: `tool_loop`.**

2. **`async fn` in traits + `dyn Trait`** — The `impl Trait` in the return position makes the trait not dyn-compatible. We use **generics** on `ToolLoop<A, E>` instead of `dyn Trait`. If you need `Box<dyn LlmAdapter>` for some reason, switch the trait method to `fn chat(&self, ...) -> Pin<Box<dyn Future + Send>>` (a.k.a. `async_trait` macro).

3. **`Compress-Archive` on Windows** — When given absolute paths via `-Path`, it strips the common root and produces a flat zip with no directory structure. Workaround: run from inside the directory and pass relative paths (`src`, `examples`, `tests`, plus root files). `Compress-Archive -Path $items -DestinationPath ...` from within `context-tools/` produces a properly nested archive.

4. **Tauri 2 ACL** — All plugin commands (dialog, fs, shell, …) are blocked by default. Must declare `permissions` in `src-tauri/capabilities/default.json`. Custom `#[tauri::command]` functions are allowed by default once registered in `invoke_handler!`.

5. **Tauri icons** — Tauri 2 requires `icon.ico` for MSI bundling (NSIS wants it too). The CLI command `npx tauri icon path/to/source.png` regenerates the full icon set from one source.

6. **`cl100k_base` ≠ Qwen tokenizer** — tiktoken-rs has no Qwen encoding. We fall back to `cl100k_base` for Qwen/Llama/Mistral/etc. — drift is ~5–15%. If precision matters for these models, future work: bundle a custom `tiktoken-rs` encoding via `tokenizers` crate (HuggingFace).

7. **Strategy truncation is naive** — Current `truncate_to_tokens` cuts at char boundaries and appends `"..."`. Doesn't preserve sentence boundaries. Marked as a quality issue but not blocking.

8. **HTTP executor `Any` downcast** — We can't downcast `&dyn ToolExecutor` to `HttpExecutor` to surface the request URL in tool_execution steps (would require `Any` bound, conflicts with `async fn` in trait). The trace records `tool_name` + `arguments` only — sufficient for debugging but URL is hidden. Workaround: log the URL in `HttpExecutor::execute` via `tracing::debug!` for now; full fix requires storing the last-request URL on the executor.

9. **No retry / circuit breaker on LLM calls** — A 429 or 5xx will bubble up as `anyhow::Error`. Future: retry-with-backoff in `OpenAiAdapter::chat`.

10. **No streaming for tool execution** — `HttpExecutor::execute` reads the full response body before returning. For streaming APIs (SSE-shaped tool responses), future work: stream into the `http-api` slot incrementally.

11. **`rusqlite::Connection` is not `Sync`** — Bit us when wiring the auto-save hook into the Tauri command handler. `Connection` contains a `RefCell` internally (its statement cache), so `Arc<Connection>` is **NOT** `Send` (it requires `T: Send + Sync`). Tauri's `#[command]` requires the returned `Future` to be `Send`. Fix: wrap the connection in `std::sync::Mutex` — `Mutex<T>` is `Send + Sync` whenever `T: Send`. All locks are short (single statement / transaction) and never held across an `.await`. **Critical**: must bind the lock guard to a local `let conn = self.lock();` before chaining `.prepare(...)?.query_map(...)` — otherwise the temporary guard is dropped at end of statement and Rust rejects the borrow.

12. **`tracing` crate must be in `src-tauri/Cargo.toml`** — The Tauri shell is a separate crate; it doesn't inherit the library's deps. Add `tracing = "0.1"` and `tracing-subscriber = "0.3"` to `ui/src-tauri/Cargo.toml` if you call `tracing::*!` macros in `commands.rs`. Without it, `commands.rs` fails with E0432 "use of unresolved module `tracing`".

## 8. Build & Test Commands

All commands below run from the **repository root** — the directory that
holds `Cargo.toml`. Inside the agent workspace that is `code/`; in a
standalone checkout it is the repo root itself. Every path in this
section is relative to that root.

```bash
# From the workspace root
cd code

# Backend library + tests
cargo build
cargo test

# Release CLI
cargo build --release --bin ct
# → target/release/ct.exe (4.7 MB)

# From ui/: frontend + Tauri
cd ui
npm install            # one-time
npm run dev           # Vite dev server (port 1420)
npm run build         # Vite production build → dist/
npm run tauri build   # Full Tauri build → bundle/msi/, bundle/nsis/, standalone .exe

# Providers page regression test (no extra npm dependency): drives the real
# built bundle in headless Edge/Chrome with a stubbed Tauri IPC, clicks both
# "add provider" buttons, fills and saves. Requires `npm run build` first.
node test/providers.e2e.mjs

# Verify trace CLI against real LLM
$env:CT_BASE_URL = 'https://ollama.apps.anspire.cn/v1'
$env:CT_API_KEY = 'sk-...'
$env:CT_MODEL = 'qwen36-27B'
ct run --design examples/weather-agent.yaml --turn '...' --mock --mock-responses '{"weather-api":"..."}'
```

## 9. Reference

- **Repository root**: the directory holding `Cargo.toml` — inside the agent workspace it is `code/`. All paths below are relative to it.
- **Build artifacts** (largest to smallest):
  - `ui/src-tauri/target/release/context-tools-ui.exe` — 33 MB, standalone
  - `ui/src-tauri/target/release/bundle/msi/Context Tools_0.6.0_x64_en-US.msi` — 12 MB
  - `ui/src-tauri/target/release/bundle/nsis/Context Tools_0.6.0_x64-setup.exe` — 7.6 MB
  - `target/release/ct.exe` — 4.7 MB, CLI

## 10. Hand-off checklist (for the next session)

When starting the next Mavis session to continue work:

- [ ] Read this file first.
- [ ] Run `cargo test` — confirm 84/84 green before changing anything.
- [ ] Run `cargo build --all-targets` — the build is warning-clean as of v0.6.0; keep it that way.
- [ ] The 5 planned features are all done; pick work from the known limitations in §7 (e.g. real `priority` / `summary` strategies, retry / backoff on LLM calls).
- [ ] If API-key handling touches your code path, run the safety check from §5.
- [ ] After any non-trivial change, update the status table in §1 and the test counts.