<script lang="ts">
  import type { Trace } from "../types";
  import StepRow from "./StepRow.svelte";

  interface Props {
    trace: Trace | null;
    /// 1-based index of the synthesis step currently being streamed.
    /// When set AND matches a step in `trace.steps`, that step's
    /// content shows the live `streamingContent` instead of its
    /// finalized copy.
    streamingStepIndex?: number | null;
    /// The accumulated text the model has emitted so far for the
    /// synthesis step. Cleared/replaced on every StepChunk event.
    streamingContent?: string;
  }

  let { trace, streamingStepIndex = null, streamingContent = "" }: Props = $props();

  const sourceIcon = $derived((source: Trace["slots"][number]["source"]) => {
    switch (source.kind) {
      case "static":
        return "📄";
      case "user_input":
        return "👤";
      case "history":
        return "🕐";
      case "tool_output":
        return "⚙️";
    }
  });

  function fmtNum(n: number): string {
    return n.toLocaleString();
  }
</script>

{#if !trace}
  <div class="empty">
    <p class="serif">No trace yet.</p>
    <p class="muted">Run a turn in the Compose view, or use “📊 Open trace” in the topbar.</p>
  </div>
{:else}
  <div class="trace">
    <div class="trace-header">
      <div>
        <span class="eyebrow">Trace · {trace.design ?? "(unknown)"}</span>
        <h2 class="serif">Turn {trace.turn_number ?? 0}</h2>
      </div>
      <div class="meta">
        <div class="meta-row">
          <span class="key">model</span>
          <span class="val mono">{trace.model ?? "?"}</span>
        </div>
        <div class="meta-row">
          <span class="key">user input</span>
          <span class="val">"{trace.user_input ?? ""}"</span>
        </div>
        <div class="meta-row">
          <span class="key">tokens</span>
          <span class="val mono">
            {fmtNum(trace.total_tokens ?? 0)} / {fmtNum(trace.context_window ?? 0)}
            ({fmtNum(Math.round((trace.utilization ?? 0) * 100))}%)
          </span>
        </div>
        <div class="meta-row">
          <span class="key">llm total</span>
          <span class="val mono">{fmtNum(trace.llm_total_tokens ?? 0)}</span>
        </div>
      </div>
    </div>

    {#if trace.warnings && trace.warnings.length > 0}
      <div class="warnings">
        {#each trace.warnings as w}
          <div class="warning mono">⚠ {w}</div>
        {/each}
      </div>
    {/if}

    {#if trace.steps && trace.steps.length > 0}
      <section class="section">
        <h3 class="serif section-title">
          Execution steps
          {#if streamingStepIndex !== null}
            <span class="live-tag">● streaming</span>
          {/if}
        </h3>
        <div class="steps">
          {#each trace.steps as step (step.step_index)}
            {@const isStreaming = streamingStepIndex === step.step_index && step.kind === "model_synthesis"}
            <StepRow
              {step}
              streamingContent={isStreaming ? streamingContent : undefined}
              streamingActive={isStreaming}
            />
          {/each}
        </div>
      </section>
    {/if}

    <section class="section">
      <h3 class="serif section-title">Final assembled context</h3>
      <div class="slots">
        {#each (trace.slots ?? []) as slot}
          <div class="slot" style:--slot-color={`var(--slot-${slot.type === "http_api" ? "httpapi" : (slot.type ?? "rules")})`}>
            <div class="slot-head">
              <span class="source-icon">{sourceIcon(slot.source)}</span>
              <span class="slot-id mono">{slot.id}</span>
              <span class="slot-type mono">{slot.type}</span>
              <span class="slot-tokens mono">{slot.token_estimate ?? 0} / {slot.budget ?? 0}</span>
            </div>
            <div class="bar">
              <div
                class="bar-fill"
                class:warn={(slot.token_estimate ?? 0) > (slot.budget ?? 0)}
                style:width={`${Math.min(100, ((slot.token_estimate ?? 0) / Math.max(1, slot.budget ?? 1)) * 100)}%`}
              ></div>
            </div>
            {#if slot.content}
              <pre class="slot-content">{slot.content}</pre>
            {:else}
              <div class="slot-content empty">(empty)</div>
            {/if}
            {#if slot.strategy_applied}
              <div class="slot-strategy mono">strategy: {slot.strategy_applied}</div>
            {/if}
            {#if slot.notes && slot.notes.length > 0}
              {#each slot.notes as note}
                <div class="slot-note mono">· {note}</div>
              {/each}
            {/if}
          </div>
        {/each}
      </div>
    </section>
  </div>
{/if}

<style>
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    height: 100%;
    color: var(--muted);
    text-align: center;
    padding: 40px;
  }
  .empty .serif {
    font-size: 22px;
    margin-bottom: 8px;
    color: var(--text);
  }
  .trace {
    /* Flex child of <main class="main">. Take remaining height so the
       inner overflow-y: auto kicks in instead of growing past the
       viewport, which would leave the tabs unreachable. */
    flex: 1;
    min-height: 0;
    padding: 20px;
    overflow-y: auto;
  }
  .trace-header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    padding: 16px 22px;
    background: white;
    border: 1px solid var(--line);
    border-radius: 14px;
    margin-bottom: 20px;
  }
  .trace-header h2 {
    font-size: 24px;
    margin-top: 4px;
  }
  .meta {
    min-width: 300px;
  }
  .meta-row {
    display: flex;
    justify-content: space-between;
    gap: 16px;
    padding: 5px 0;
    font-size: 12.5px;
    border-bottom: 1px dashed var(--line-soft);
  }
  .meta-row:last-child {
    border-bottom: none;
  }
  .meta-row .key {
    color: var(--muted);
    flex-shrink: 0;
  }
  .meta-row .val {
    color: var(--text);
    text-align: right;
  }
  .warnings {
    margin-bottom: 16px;
  }
  .warning {
    padding: 8px 12px;
    background: var(--accent-warn-soft);
    color: var(--accent-warn);
    border-radius: 8px;
    margin-bottom: 6px;
    font-size: 12px;
  }
  .section {
    margin-bottom: 28px;
  }
  .section-title {
    font-size: 18px;
    margin-bottom: 12px;
    color: var(--text);
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .live-tag {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 3px 10px;
    background: var(--primary-soft);
    color: var(--primary);
    border-radius: 999px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.02em;
  }
  .live-tag::before {
    content: "";
    width: 7px; height: 7px;
    border-radius: 50%;
    background: var(--primary);
    animation: blink-dot 1.2s ease-in-out infinite;
  }
  @keyframes blink-dot {
    0%, 100% { opacity: 1; }
    50%      { opacity: 0.35; }
  }
  .steps {
    margin-left: 22px;
    border-left: 2px dashed var(--line);
    padding-left: 14px;
  }
  .slots {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .slot {
    background: white;
    border: 1px solid var(--line);
    border-radius: 10px;
    overflow: hidden;
    position: relative;
  }
  .slot::before {
    content: "";
    position: absolute;
    left: 0; top: 0; bottom: 0;
    width: 3px;
    background: var(--slot-color);
  }
  .slot-head {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 9px 14px 9px 18px;
    border-bottom: 1px solid var(--line-soft);
    font-size: 12.5px;
  }
  .source-icon {
    font-size: 14px;
  }
  .slot-id {
    font-weight: 600;
    color: var(--text);
  }
  .slot-type {
    color: var(--muted);
    font-size: 10.5px;
    background: var(--line-soft);
    padding: 2px 7px;
    border-radius: 4px;
  }
  .slot-tokens {
    margin-left: auto;
    color: var(--text-mid);
  }
  .bar {
    height: 4px;
    background: var(--line-soft);
    overflow: hidden;
  }
  .bar-fill {
    height: 100%;
    background: var(--primary);
  }
  .bar-fill.warn {
    background: var(--accent-warn);
  }
  .slot-content {
    padding: 10px 14px 10px 18px;
    font-family: "JetBrains Mono", monospace;
    font-size: 11.5px;
    color: var(--text-mid);
    white-space: pre-wrap;
    max-height: 220px;
    overflow-y: auto;
    line-height: 1.55;
  }
  .slot-content.empty {
    color: var(--muted);
    font-style: italic;
  }
  .slot-strategy {
    padding: 4px 14px 4px 18px;
    color: var(--primary);
    font-size: 11px;
  }
  .slot-note {
    padding: 2px 14px 4px 18px;
    color: var(--muted);
    font-size: 11px;
  }
</style>