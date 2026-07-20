<script lang="ts">
  import type { Step } from "../types";

  interface Props {
    step: Step;
    /// When set, this step's synthesis content displays this string
    /// instead of the static `step.details.content`. Used while the
    /// model is streaming the final answer.
    streamingContent?: string;
    /// Whether the synthesis step is currently being streamed from
    /// the model. Drives a soft-pulse cursor after the partial content.
    streamingActive?: boolean;
  }

  let { step, streamingContent, streamingActive }: Props = $props();

  const icon = $derived(
    step.kind === "model_decision" ? "🧠" :
    step.kind === "tool_execution" ? "⚙️" :
    step.kind === "model_synthesis" ? "✨" :
    "❓",
  );

  const kindClass = $derived(
    step.kind === "model_decision" ? "decision" :
    step.kind === "tool_execution" ? "tool" :
    "synthesis",
  );

  function fmtMs(ms: number): string {
    if (ms < 1000) return `${ms}ms`;
    return `${(ms / 1000).toFixed(2)}s`;
  }
</script>

<div class="step" class:decision={kindClass === "decision"} class:tool={kindClass === "tool"} class:synthesis={kindClass === "synthesis"}>
  <div class="step-rail"></div>
  <div class="step-card">
    <div class="step-header">
      <div class="step-title">
        <span class="step-icon">{icon}</span>
        <span class="step-num mono">Step {step.step_index}</span>
      </div>
      <span class="step-action mono">{step.kind.replace("_", " ")} · {fmtMs(step.latency_ms)}</span>
    </div>

    {#if step.kind === "model_decision" && step.details_kind === "model_decision"}
      <div class="step-body">
        <div class="kv"><span class="k">messages sent</span><span class="v mono">{step.messages_count ?? 0}</span></div>
        <div class="kv"><span class="k">tool_calls</span><span class="v mono">{step.tool_calls_count ?? 0}</span></div>
        {#if step.finish_reason}
          <div class="kv"><span class="k">finish</span><span class="v mono">{step.finish_reason}</span></div>
        {/if}
        {#if step.total_tokens}
          <div class="kv">
            <span class="k">tokens</span>
            <span class="v mono">{step.prompt_tokens}+{step.completion_tokens}={step.total_tokens}</span>
          </div>
        {/if}
      </div>
    {/if}

    {#if step.kind === "tool_execution" && step.details_kind === "tool_execution"}
      <div class="step-body">
        <div class="kv"><span class="k">tool</span><span class="v mono">{step.tool_name ?? "?"}</span></div>
        <div class="kv"><span class="k">args</span><span class="v mono args">{JSON.stringify(step.arguments ?? {})}</span></div>
        <div class="kv"><span class="k">result</span>
          <span class="v">
            {#if step.success}
              <span class="badge ok">ok</span>
            {:else}
              <span class="badge err">failed</span>
            {/if}
          </span>
        </div>
        {#if step.content_preview}
          <div class="preview">{step.content_preview}</div>
        {/if}
        {#if step.error}
          <div class="error mono">{step.error}</div>
        {/if}
      </div>
    {/if}

    {#if step.kind === "model_synthesis" && step.details_kind === "model_synthesis"}
      <div class="step-body synthesis-body">
        <div class="final-msg" class:streaming={streamingActive}>
          {streamingContent !== undefined ? streamingContent : (step.content ?? "")}{#if streamingActive}<span class="cursor">▍</span>{/if}
        </div>
        {#if !streamingActive && step.total_tokens}
          <div class="kv footer">
            <span class="k">tokens</span>
            <span class="v mono">{step.prompt_tokens}+{step.completion_tokens}={step.total_tokens}</span>
          </div>
        {/if}
      </div>
    {/if}
  </div>
</div>

<style>
  .step {
    position: relative;
    padding: 10px 0;
  }
  .step-card {
    background: white;
    border: 1px solid var(--line);
    border-radius: 10px;
    overflow: hidden;
  }
  .step-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 9px 14px;
    background: #fbfaf5;
    border-bottom: 1px solid var(--line-soft);
  }
  .step-title {
    display: flex;
    align-items: center;
    gap: 9px;
  }
  .step-icon {
    width: 24px; height: 24px;
    border-radius: 6px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    font-size: 14px;
    line-height: 1;
    flex-shrink: 0;
  }
  .step.decision .step-icon { background: rgba(47, 111, 94, 0.12); }
  .step.tool .step-icon { background: rgba(201, 123, 63, 0.14); }
  .step.synthesis .step-icon { background: rgba(90, 122, 154, 0.14); }
  .step-num {
    font-size: 11.5px;
    font-weight: 500;
    color: var(--primary);
  }
  .step-action {
    font-size: 11px;
    color: var(--muted);
    letter-spacing: 0.02em;
    text-transform: capitalize;
  }
  .step-body {
    padding: 12px 14px;
  }
  .kv {
    display: flex;
    align-items: center;
    font-size: 12.5px;
    padding: 4px 0;
    gap: 10px;
  }
  .kv .k {
    color: var(--muted);
    width: 110px;
    flex-shrink: 0;
  }
  .kv .v {
    color: var(--text);
    flex: 1;
  }
  .kv .v.args {
    word-break: break-all;
    font-size: 11.5px;
  }
  .kv.footer {
    margin-top: 8px;
    padding-top: 8px;
    border-top: 1px dashed var(--line-soft);
  }
  .badge {
    display: inline-block;
    padding: 2px 8px;
    border-radius: 4px;
    font-family: "JetBrains Mono", monospace;
    font-size: 11px;
    font-weight: 500;
  }
  .badge.ok {
    background: var(--primary-soft);
    color: var(--primary);
  }
  .badge.err {
    background: var(--accent-danger-soft);
    color: var(--accent-danger);
  }
  .preview {
    margin-top: 8px;
    padding: 8px 10px;
    background: #fbfaf5;
    border: 1px solid var(--line-soft);
    border-radius: 6px;
    font-family: "JetBrains Mono", monospace;
    font-size: 11.5px;
    color: var(--text-mid);
    white-space: pre-wrap;
    max-height: 180px;
    overflow-y: auto;
  }
  .error {
    margin-top: 6px;
    padding: 6px 10px;
    background: var(--accent-danger-soft);
    color: var(--accent-danger);
    border-radius: 6px;
    font-size: 11.5px;
  }
  .synthesis-body {
    background: var(--primary-soft);
    border-radius: 0 0 10px 10px;
  }
  .final-msg {
    color: var(--text);
    font-size: 14px;
    line-height: 1.6;
    white-space: pre-wrap;
  }
  .final-msg.streaming {
    /* Soft pulse to draw attention to the live area. */
    background: linear-gradient(90deg, transparent, rgba(47, 111, 94, 0.05), transparent);
    background-size: 200% 100%;
    animation: pulse 1.6s ease-in-out infinite;
  }
  .cursor {
    display: inline-block;
    margin-left: 2px;
    color: var(--primary);
    animation: blink 1s steps(2) infinite;
  }
  @keyframes pulse {
    0%   { background-position: 200% 0; }
    100% { background-position: -200% 0; }
  }
  @keyframes blink {
    0%, 50%  { opacity: 1; }
    51%, 100% { opacity: 0; }
  }
</style>