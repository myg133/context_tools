# Context Tools

**A prompt / context runtime debugger for prompt engineers.**

Compose slot-based prompt templates on a canvas, let tools fill them at
runtime, observe the assembled context in a per-turn trace, and A/B
compare orderings to find the best prompt for a model.

## Status

✅ Vertical slice 4 — **end-to-end working**.

`ct run` ships. Real LLM calls go through `reqwest` against any OpenAI-compatible endpoint. Tools fire real HTTP or use canned mocks. Each turn emits a `Trace` with a full nested `steps[]` array (model decision → tool execution → model synthesis).

What's working:
- ✅ Design YAML schema (`examples/weather-agent.yaml`)
- ✅ Type-safe parsing + structural validation
- ✅ **Assembler** — slot ordering by position, content resolution, overflow strategies
- ✅ **Strategies** — `fixed` (with ±N% elastic), `rolling` (turn-level filter + text truncate), `priority`/`summary` (stubs that truncate)
- ✅ **Trace** — per-turn JSON trace with token estimates, source provenance, strategy notes, **nested `steps[]`**
- ✅ **OpenAI-compatible adapter** — fully wired to reqwest (rustls, async); covers OpenAI / Azure / OpenRouter / Together / Groq / DeepSeek / Ollama / vLLM
- ✅ **Slot → messages translation** — system/histroy/user/tool_calls/tool_results all mapped to OpenAI message shape
- ✅ **Tool executor** — `MockExecutor` (canned); `HttpExecutor::execute` (real reqwest); `HttpExecutor::build_request` for inspection; auth header resolution from env vars
- ✅ **`ct run`** — async CLI with `--mock` / `--mock-responses` / `--base-url` / `--api-key` / `--model` / `--max-steps` / `--timeout-ms` / `--out`
- ✅ **Tool loop driver** — model ↔ tools cycle, max-steps guard, final response extraction, step recording
- ✅ **API key safety** — never logged, never echoed in errors, only sent as `Authorization: Bearer …` over HTTPS
- ✅ **53 tests** — assembler (11) + executor integration (12) + executor unit (13) + openai_compat (12) + loop (5)

What's next (next iteration):
- ⏳ Real tokenization — tiktoken-rs or Anthropic tokenizer (replace `CharEstimator`)
- ⏳ Streaming responses (SSE)
- ⏳ Multi-turn driver (`ct run --turns a,b,c` or REPL)
- ⏳ Trace persistence (SQLite) and replay
- ⏳ Compare mode (run two variants side-by-side, diff output)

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
```

Sample trace output: [`examples/expected-trace.json`](./examples/expected-trace.json).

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
    │            └── token estimation (chars / 3 MVP heuristic)
    ▼
Trace (JSON) ←── source provenance + per-slot notes + warnings
```

Next iteration will add:

```
Trace
    │
    ▼
llm/anthropic.rs (OpenAI-compat) ──► tool_use loop
    │
    ▼
executor.rs ──► HTTP-API tool calls
    │
    ▼
Trace.Step[] (nested per LLM/tool cycle within a turn)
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

- `fixed { elasticity: N }` — hard ±N% around the budget target
- `priority` — drop content by slot priority when over
- `rolling { n: N }` — keep only the latest N items
- `summary` — LLM-summarize oldest content when over

## Architecture

```
design.yaml
    │
    ▼
parser.rs ──► Design (typed Rust struct)
    │
    ▼
assembler.rs ──► ordered slot assembly per turn
    │
    ▼
llm/anthropic.rs (OpenAI-compat) ──► tool_use loop
    │
    ▼
executor.rs ──► HTTP-API tool calls
    │
    ▼
trace.rs ──► per-turn trace JSON
```

## License

MIT OR Apache-2.0