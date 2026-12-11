<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import type {
    DimensionUsage,
    ImportStats,
    SessionUsage,
    TokenTotals,
  } from "../types";

  type Dimension = "sessions" | "day" | "model" | "agent";

  const DIMENSIONS: Dimension[] = ["sessions", "day", "model", "agent"];

  let dimension = $state<Dimension>("sessions");
  let totals = $state<TokenTotals | null>(null);
  let sessions = $state<SessionUsage[]>([]);
  let buckets = $state<DimensionUsage[]>([]);
  let loading = $state(false);
  let importing = $state(false);
  let errorMsg = $state<string | null>(null);
  let lastImport = $state<ImportStats | null>(null);

  /// The six token classes, in display order. The colors are reused by
  /// the legend and by every bar in the view.
  const SEGMENTS = [
    { key: "input_tokens", label: "input", cls: "seg-input" },
    { key: "cache_read_tokens", label: "cache read", cls: "seg-cache-read" },
    { key: "cache_write_tokens", label: "cache write", cls: "seg-cache-write" },
    { key: "output_tokens", label: "output", cls: "seg-output" },
    { key: "reasoning_tokens", label: "reasoning", cls: "seg-reasoning" },
  ] as const;

  /// The order the segments are stacked in.
  const ORDER = [
    "input_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "output_tokens",
    "reasoning_tokens",
  ] as const;

  type Counters = {
    input_tokens: number;
    output_tokens: number;
    reasoning_tokens: number;
    cache_read_tokens: number;
    cache_write_tokens: number;
  };

  interface Row extends Counters {
    key: string;
    title: string;
    subtitle: string;
    llm_calls: number;
    prompt_tokens: number;
    total_tokens: number;
    cache_hit_ratio: number | null;
  }

  const rows = $derived.by((): Row[] => {
    if (dimension === "sessions") {
      return sessions.map((s) => ({
        key: `${s.source}:${s.session_id}`,
        title: s.title ?? s.session_id,
        subtitle: `${s.source} · ${s.session_id}`,
        llm_calls: s.llm_calls,
        input_tokens: s.input_tokens,
        output_tokens: s.output_tokens,
        reasoning_tokens: s.reasoning_tokens,
        cache_read_tokens: s.cache_read_tokens,
        cache_write_tokens: s.cache_write_tokens,
        prompt_tokens: s.prompt_tokens,
        total_tokens: s.total_tokens,
        cache_hit_ratio: s.cache_hit_ratio,
      }));
    }
    return buckets.map((b) => ({
      key: b.key,
      title: b.key,
      subtitle: `${b.totals.llm_calls} call${b.totals.llm_calls === 1 ? "" : "s"}`,
      llm_calls: b.totals.llm_calls,
      input_tokens: b.totals.input_tokens,
      output_tokens: b.totals.output_tokens,
      reasoning_tokens: b.totals.reasoning_tokens,
      cache_read_tokens: b.totals.cache_read_tokens,
      cache_write_tokens: b.totals.cache_write_tokens,
      prompt_tokens: b.totals.prompt_tokens,
      total_tokens: b.totals.total_tokens,
      cache_hit_ratio: b.totals.cache_hit_ratio,
    }));
  });

  /// The widest bar in the view — every bar is scaled against it.
  const maxTotal = $derived(Math.max(1, ...rows.map((r) => r.total_tokens)));

  async function load() {
    loading = true;
    errorMsg = null;
    try {
      totals = await invoke<TokenTotals>("usage_totals");
      if (dimension === "sessions") {
        sessions = await invoke<SessionUsage[]>("usage_sessions", { limit: 50 });
      } else {
        buckets = await invoke<DimensionUsage[]>("usage_by_dimension", { dimension });
      }
    } catch (e) {
      errorMsg = `usage query failed: ${e}`;
    } finally {
      loading = false;
    }
  }

  async function runImport() {
    importing = true;
    errorMsg = null;
    try {
      lastImport = await invoke<ImportStats>("usage_import", { source: null });
      await load();
    } catch (e) {
      errorMsg = `import failed: ${e}`;
    } finally {
      importing = false;
    }
  }

  $effect(() => {
    // Re-query whenever the dimension changes.
    dimension;
    load();
  });

  /// Width of one segment, in the 100-unit viewBox.
  function segmentWidth(value: number): number {
    return (value / maxTotal) * 100;
  }

  /// Offset of a segment inside the stacked bar (100-unit viewBox).
  function segmentOffset(counters: Counters, key: string): number {
    let acc = 0;
    for (const k of ORDER) {
      if (k === key) break;
      acc += counters[k];
    }
    return (acc / maxTotal) * 100;
  }

  /// Format a cache hit ratio. An unknown ratio (empty prompt) shows
  /// as an em dash — never as 0%.
  function formatRatio(ratio: number | null): string {
    return ratio === null ? "—" : `${(ratio * 100).toFixed(1)}%`;
  }

  function formatTokens(n: number): string {
    return n.toLocaleString("en-US");
  }
</script>

<div class="usage-view">
  <div class="toolbar">
    <div class="dims">
      {#each DIMENSIONS as d (d)}
        <button
          class="dim-btn"
          class:active={dimension === d}
          onclick={() => (dimension = d)}
        >
          {d}
        </button>
      {/each}
    </div>
    <div class="toolbar-actions">
      {#if lastImport}
        <span class="mono muted small">
          imported {lastImport.inserted}, already present {lastImport.skipped}
        </span>
      {/if}
      <button class="btn" disabled={importing} onclick={runImport}>
        {importing ? "Importing…" : "⇩ Import agent usage"}
      </button>
    </div>
  </div>

  {#if errorMsg}
    <div class="error mono">⚠ {errorMsg}</div>
  {/if}

  <!-- Global totals -->
  <section class="card">
    <header class="card-header">
      <span class="eyebrow">All sessions</span>
      {#if totals}
        <span class="mono muted small">
          {totals.llm_calls} LLM call{totals.llm_calls === 1 ? "" : "s"}
        </span>
      {/if}
    </header>

    {#if totals}
      <div class="totals-grid">
        <div class="total-cell">
          <div class="total-key">input</div>
          <div class="total-val mono">{formatTokens(totals.input_tokens)}</div>
        </div>
        <div class="total-cell">
          <div class="total-key">cache read</div>
          <div class="total-val mono">{formatTokens(totals.cache_read_tokens)}</div>
        </div>
        <div class="total-cell">
          <div class="total-key">cache write</div>
          <div class="total-val mono">{formatTokens(totals.cache_write_tokens)}</div>
        </div>
        <div class="total-cell">
          <div class="total-key">output</div>
          <div class="total-val mono">{formatTokens(totals.output_tokens)}</div>
        </div>
        <div class="total-cell">
          <div class="total-key">reasoning</div>
          <div class="total-val mono">{formatTokens(totals.reasoning_tokens)}</div>
        </div>
        <div class="total-cell">
          <div class="total-key">prompt</div>
          <div class="total-val mono">{formatTokens(totals.prompt_tokens)}</div>
        </div>
        <div class="total-cell">
          <div class="total-key">total</div>
          <div class="total-val mono">{formatTokens(totals.total_tokens)}</div>
        </div>
        <div class="total-cell highlight">
          <div class="total-key">cache hit</div>
          <div class="total-val mono">{formatRatio(totals.cache_hit_ratio)}</div>
        </div>
      </div>

      <!-- The six token classes, stacked -->
      <div class="bar-block">
        <svg
          class="stack"
          viewBox="0 0 100 10"
          preserveAspectRatio="none"
          role="img"
          aria-label="token distribution"
        >
          {#each SEGMENTS as seg (seg.key)}
            {@const v = totals[seg.key]}
            {#if v > 0}
              <rect
                class={seg.cls}
                x={segmentOffset(totals, seg.key)}
                y="0"
                width={segmentWidth(v)}
                height="10"
              />
            {/if}
          {/each}
        </svg>
      </div>

      <!-- The cache hit ratio gets its own bar — it is the headline
           number of the agent scenario, not a footnote in the
           breakdown. -->
      <div class="bar-block ratio-block">
        <div class="ratio-label eyebrow">cache hit ratio</div>
        <svg
          class="stack ratio"
          viewBox="0 0 100 8"
          preserveAspectRatio="none"
          role="img"
          aria-label="cache hit ratio"
        >
          <rect class="seg-rest" x="0" y="0" width="100" height="8" />
          {#if totals.cache_hit_ratio !== null}
            <rect
              class="seg-cache-read"
              x="0"
              y="0"
              width={totals.cache_hit_ratio * 100}
              height="8"
            />
          {/if}
        </svg>
        <div class="ratio-value mono">{formatRatio(totals.cache_hit_ratio)}</div>
      </div>
    {/if}
  </section>

  <!-- Per-bucket breakdown -->
  <section class="card">
    <header class="card-header">
      <span class="eyebrow">By {dimension}</span>
      <span class="mono muted small">{rows.length} bucket{rows.length === 1 ? "" : "s"}</span>
    </header>

    {#if loading}
      <div class="empty muted">Loading…</div>
    {:else if rows.length === 0}
      <div class="empty muted">
        No usage recorded yet — run a turn, or import an external agent log.
      </div>
    {:else}
      <div class="legend">
        {#each SEGMENTS as seg (seg.key)}
          <span class="legend-item">
            <span class="swatch {seg.cls}"></span>
            {seg.label}
          </span>
        {/each}
      </div>

      <div class="rows">
        {#each rows as row (row.key)}
          <div class="row">
            <div class="row-head">
              <div class="row-title">{row.title}</div>
              <div class="row-sub mono muted small">{row.subtitle}</div>
            </div>
            <svg
              class="stack"
              viewBox="0 0 100 10"
              preserveAspectRatio="none"
              role="img"
              aria-label={`token distribution for ${row.title}`}
            >
              {#each SEGMENTS as seg (seg.key)}
                {@const v = row[seg.key]}
                {#if v > 0}
                  <rect
                    class={seg.cls}
                    x={segmentOffset(row, seg.key)}
                    y="0"
                    width={segmentWidth(v)}
                    height="10"
                  />
                {/if}
              {/each}
            </svg>
            <div class="row-foot mono small">
              <span>{formatTokens(row.total_tokens)} total</span>
              <span>· {formatTokens(row.prompt_tokens)} prompt</span>
              <span>· {row.llm_calls} calls</span>
              <span class="ratio-tag">· cache hit {formatRatio(row.cache_hit_ratio)}</span>
            </div>
          </div>
        {/each}
      </div>
    {/if}
  </section>
</div>

<style>
  .usage-view {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 16px 22px 28px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }
  .dims {
    display: flex;
    gap: 4px;
  }
  .dim-btn {
    border: 1px solid var(--line);
    background: white;
    border-radius: 6px;
    padding: 4px 12px;
    font-size: 11.5px;
    text-transform: capitalize;
    color: var(--muted);
    cursor: pointer;
  }
  .dim-btn.active {
    background: var(--primary-soft);
    border-color: var(--primary);
    color: var(--primary);
  }
  .toolbar-actions {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .error {
    padding: 8px 12px;
    background: var(--accent-danger-soft);
    color: var(--accent-danger);
    font-size: 12px;
    border-radius: 6px;
  }
  .card {
    background: white;
    border: 1px solid var(--line);
    border-radius: 10px;
    padding: 12px 16px 16px;
  }
  .card-header {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    margin-bottom: 10px;
  }
  .totals-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(110px, 1fr));
    gap: 8px;
  }
  .total-cell {
    background: #fbfaf5;
    border: 1px solid var(--line-soft);
    border-radius: 8px;
    padding: 6px 9px;
  }
  .total-cell.highlight {
    border-color: var(--primary);
    background: var(--primary-soft);
  }
  .total-key {
    font-size: 10px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--muted);
    margin-bottom: 2px;
  }
  .total-val {
    font-size: 14px;
    color: var(--text);
  }
  .bar-block {
    margin-top: 12px;
  }
  .ratio-block {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .ratio-label {
    white-space: nowrap;
  }
  .ratio-value {
    font-size: 12px;
    color: var(--text-mid);
    min-width: 52px;
  }
  .stack {
    width: 100%;
    height: 12px;
    display: block;
    border-radius: 3px;
    overflow: hidden;
    background: var(--line-soft);
  }
  .stack.ratio {
    height: 10px;
  }
  .seg-input { fill: #4a7dbd; }
  .seg-cache-read { fill: #2f9e6e; }
  .seg-cache-write { fill: #7a5cc4; }
  .seg-output { fill: #d08a2e; }
  .seg-reasoning { fill: #b5544a; }
  .seg-rest { fill: #d9d6cc; }
  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: 12px;
    margin-bottom: 10px;
    font-size: 11px;
    color: var(--muted);
  }
  .legend-item {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }
  .swatch {
    width: 9px;
    height: 9px;
    border-radius: 2px;
    display: inline-block;
  }
  .rows {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .row {
    border-top: 1px solid var(--line-soft);
    padding-top: 9px;
  }
  .row:first-child {
    border-top: 0;
    padding-top: 0;
  }
  .row-title {
    font-size: 12.5px;
    color: var(--text);
  }
  .row-sub {
    margin-bottom: 4px;
  }
  .row-foot {
    margin-top: 4px;
    color: var(--muted);
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }
  .ratio-tag {
    color: var(--primary);
  }
  .empty {
    padding: 18px 0;
    font-size: 12.5px;
    text-align: center;
  }
  .small {
    font-size: 11px;
  }
  .muted {
    color: var(--muted);
  }
</style>
