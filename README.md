# Context Tools

**A prompt / context runtime debugger for prompt engineers.**

Compose slot-based prompt templates on a canvas, let tools fill them at
runtime, observe the assembled context in a per-turn trace, and A/B
compare orderings to find the best prompt for a model.

## Status

**v0.6.0** — the vertical slice is **end-to-end working**.

`ct run` ships. Real LLM calls go through `reqwest` against any OpenAI-compatible endpoint. Tools fire real HTTP or use canned mocks. Each turn emits a `Trace` with a full nested `steps[]` array (model decision → tool execution → model synthesis).

What's working:
- ✅ Design YAML schema (`examples/weather-agent.yaml`)
- ✅ Type-safe parsing + structural validation
- ✅ **Assembler** — slot ordering by position, content resolution, overflow strategies
- ✅ **Strategies** — `fixed` (with ±N% elastic) and `rolling` (turn-level filter + text truncate) are real implementations; `priority` / `summary` are stubs — `priority` truncates a **text slot** to its budget, `summary` keeps **every history turn** and only truncates as well when the assembled text is over budget (see [Strategies](#strategies))
- ✅ **Trace** — per-turn JSON trace with token estimates, source provenance, strategy notes, **nested `steps[]`**
- ✅ **OpenAI-compatible adapter** — fully wired to reqwest (rustls, async); covers OpenAI / Azure / OpenRouter / Together / Groq / DeepSeek / Ollama / vLLM
- ✅ **Slot → messages translation** — system / history / user / tool_calls / tool_results all mapped to OpenAI message shape
- ✅ **Tool executor** — `MockExecutor` (canned); `HttpExecutor::execute` (real reqwest); `HttpExecutor::build_request` for inspection; auth header resolution from env vars
- ✅ **`ct run`** — async CLI with `--mock` / `--mock-responses` / `--base-url` / `--api-key` / `--model` / `--max-steps` / `--timeout-ms` / `--out`
- ✅ **Tool loop driver** — model ↔ tools cycle, max-steps guard, final response extraction, step recording
- ✅ **Real tokenization** — tiktoken-rs (`cl100k_base` / `o200k_base` picked per model id), with a `chars / 3` fallback
- ✅ **Streaming responses (SSE)** — custom SSE parser over fragmented bytes, CRLF / LF endings, comments, unknown fields and the `data: [DONE]` sentinel
- ✅ **Multi-turn driver (REPL)** — `MultiTurnSession` over SQLite: conversations + turns persisted, prior turns rehydrated into the tool loop
- ✅ **Trace persistence (SQLite)** — runs stored under `~/.ct/runs.db`; list / get / delete, and replay from a stored trace
- ✅ **Compare mode (A/B)** — two variants run side-by-side in parallel, with a changed-slot / token / step diff summary
- ✅ **Token usage analysis** — one normalized model (input / output / reasoning / cache read / cache write + cache hit ratio) for this tool's own runs **and** imported external agent logs; SQL aggregation, `ct usage` CLI, and a Usage view with hand-written SVG charts. **Token metrics only** — no monetary value is read, stored or shown
- ✅ **API key safety** — never logged, never echoed in errors, only sent as `Authorization: Bearer …` over HTTPS
- ✅ **111 tests** — lib unit (45) + assembler (11) + executor (12) + loop (7) + openai_compat (12) + usage (24)

All five planned features are done: tiktoken tokenization, SSE streaming, multi-turn REPL, SQLite persistence, and A/B compare.

Known limitations (full list in [DEVELOPMENT.md](./DEVELOPMENT.md) §7):
- `priority` truncates a text slot to its budget and `summary` keeps every history turn — priority-based dropping and LLM summarisation are not implemented yet.
- Tool-call deltas are not streamed inline; the MVP streams the final synthesis text only.
- No retry / backoff on LLM calls, and tool execution is not streamed.

## Quick start

```bash
# Build
cargo build

# Run all tests
cargo test

# Validate a design
cargo run -- validate examples/weather-agent.yaml

# Assemble a single turn, dump trace JSON (no LLM call)
cargo run -- trace \
  --design examples/weather-agent.yaml \
  --turn "上海今天天气怎么样？" \
  --history '[{"user":"hi","assistant":"hello"}]' \
  --tools '{"weather-api":"{\"temp\":25}"}'

# Import external agent token usage (the source is opened read-only)
cargo run -- usage import

# Query the token usage — token metrics only
cargo run -- usage sessions --limit 20
cargo run -- usage summary

# Inspect the shared provider config (never prints key values)
cargo run -- config show
cargo run -- config path
```

Sample trace output: [`examples/expected-trace.json`](./examples/expected-trace.json).

## Provider configuration

The CLI and the desktop app share **one** file: `~/.ct/config.toml`
(same directory as `runs.db`). Without it everything behaves exactly as
before — Ollama's `http://localhost:11434/v1`, no key, the design's own
`model:`.

```toml
default_provider = "deepseek"

[[providers]]
name          = "deepseek"
base_url      = "https://api.deepseek.com/v1"
api_key       = "sk-..."            # either a plaintext key …
# api_key_env = "DEEPSEEK_API_KEY"   # … or the NAME of an env var (not both)
default_model = "deepseek-chat"
models        = ["deepseek-chat", "deepseek-reasoner"]

[[providers]]
name         = "ollama"
base_url     = "http://localhost:11434/v1"
default_model = "qwen2.5:7b"
models       = ["qwen2.5:7b", "llama3.1:8b"]
```

`providers` is ordered and `name` must be unique. `models` may be empty —
the provider then accepts any model id typed by the user.

### Priority

`explicit flag / UI override > config file > environment > built-in default`

The config file deliberately outranks `CT_BASE_URL` / `CT_API_KEY` (the
file is a deliberate user statement; the env is often global and
temporary). Model resolution is:

`--model` → `default_model` → `models[0]` → `CT_MODEL` → the design's `model:`

### API keys

Exactly one of `api_key` / `api_key_env` may be set — both together is a
configuration error, as is an `api_key_env` variable that is missing or
empty. A provider with neither is legal (local endpoints without auth).
Keys are never logged, never written to trace JSON, never shown in the
UI (the Providers page shows a mask such as `sk-…abcd`, and an
untouched key field is written back unchanged).

`ct run --provider <name>` (and `--base-url` / `--api-key` / `--model`
overrides) work on top of the file. A missing file is silent; a broken
file is an error naming the path (and the line, for syntax errors).

### Windows paths in the file

TOML basic strings treat `\` as an escape, so a Windows path must be
doubled (`"C:\\dir\\x"`) or written as a literal string (`'C:\dir\x'`).
`base_url` values (`http://…`) are unaffected.

### Test connection (UI)

`GET {base_url}/models` distinguishes four outcomes: reachable,
authentication rejected (401/403), endpoint missing (404 — reported as
"cannot verify via /models", *not* as a config error), and unreachable.

## Architecture

```
design.yaml
    │
    ▼
parser.rs ──► Design (typed Rust struct) ──► validate()
    │
    ▼
assembler.rs ──► ordered slot assembly per turn
    │            ├── position ordering (anchor → middle → last)
    │            ├── content resolution (static / user / history / tools / http-api)
    │            ├── overflow strategy application
    │            └── token estimation (tiktoken-rs, `chars / 3` fallback)
    ▼
llm/openai_compat.rs ──► OpenAI-compatible chat / SSE stream
    │
    ▼
executor/http.rs ──► HTTP-API tool calls
    │
    ▼
tool_loop.rs ──► model ↔ tools cycle (max-steps guard)
    │
    ▼
trace.rs ──► per-turn trace JSON (nested `steps[]`)
    │
    ├──► store.rs ──► SQLite persistence (~/.ct/runs.db)
    └──► compare.rs ──► A/B diff summary
```

## Design schema

```yaml
name: weather-agent
model: claude-sonnet-4.5
context_window: 200000
slots:
  - id: system
    type: rules
    budget: 1000
    strategy: { kind: fixed, elasticity: 5 }
    content: "..."
```

### Slot kinds

| Kind       | Filled by              | Position      |
| ---------- | ---------------------- | ------------- |
| `rules`    | static content         | `anchor`      |
| `skills`   | skill registry         | `after`       |
| `tools`    | declared tool specs    | `after`       |
| `http-api` | tool execution results | `after`       |
| `history`  | turn accumulator       | `dynamic`     |
| `user`     | current turn input     | `last`        |

### Strategies

All strategies are **deterministic** given the same inputs so traces
are replayable.

**Real implementations:**
- `fixed { elasticity: N }` — hard ±N% around the budget target
- `rolling { n: N }` — keep only the latest N items

**Stubs** (no priority ordering, no LLM summarisation):
- `priority` — a **text-level** stub: when the resolved content is over the slot budget it is truncated to that budget, and the trace records the label `"priority (stub: truncate)"` plus the note `priority strategy stub: truncated to budget`. Dropping by slot priority is **not** implemented.
- `summary` — a **history-level** stub on a `history` slot: it keeps *every* turn and records the note `summary strategy stub: keeping all turns; LLM compression not yet implemented`. LLM-summarizing older turns is **not** implemented. On a text slot `summary` would act text-level, like `priority`.

How the two levels surface in a trace:

| Slot kind | Strategy | History-level note | Text-level note | `strategy_applied` label |
|---|---|---|---|---|
| text slot (`rules` / `skills` / …) | `priority` | — | only when over budget: `priority strategy stub: truncated to budget` | only when over budget: `priority (stub: truncate)` |
| text slot | `summary` | — | only when over budget: `summary strategy stub: truncated to budget` | only when over budget: `summary (stub: truncate)` |
| `history` slot | `summary` | **always**: `summary strategy stub: keeping all turns; LLM compression not yet implemented` | only when over budget, added on top: `summary strategy stub: truncated to budget` | only when over budget: `summary (stub: truncate)` |

The history-level note is unconditional — a `history` slot carries it even when it sits far inside its budget. The text-level note and the `strategy_applied` label appear only when the resolved content actually exceeds the slot budget. Either way the trace shows that the real strategy did not run.

> The demo design [`examples/weather-agent.yaml`](./examples/weather-agent.yaml) uses the two stub strategies deliberately: the `persona` slot uses `priority` and the `conversation` slot uses `summary`. Both are annotated inline in that file.

## License

MIT OR Apache-2.0