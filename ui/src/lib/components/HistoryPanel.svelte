<script lang="ts">
  import type { Trace } from "../types";

  interface RunRecord {
    id: number;
    design_name: string;
    design_path: string;
    model: string;
    user_input: string;
    final_response: string;
    total_tokens: number;
    llm_total_tokens: number;
    timestamp: string;
    trace_json: string;
  }

  interface Props {
    runs: RunRecord[];
    loading: boolean;
    onSelect: (run: RunRecord) => void;
    onRefresh: () => void;
  }

  let { runs, loading, onSelect, onRefresh }: Props = $props();

  // Format timestamp for compact display.
  function fmtTime(ts: string): string {
    try {
      const d = new Date(ts);
      const now = new Date();
      const diff = (now.getTime() - d.getTime()) / 1000;
      if (diff < 60) return "just now";
      if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
      if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
      return d.toLocaleDateString();
    } catch {
      return ts.slice(0, 16);
    }
  }

  function preview(text: string, max: number = 60): string {
    if (text.length <= max) return text;
    return text.slice(0, max) + "…";
  }
</script>

<div class="history">
  <div class="history-header">
    <span class="eyebrow">Recent runs</span>
    <button class="btn-icon" onclick={onRefresh} title="Refresh" disabled={loading}>
      {loading ? "⟳" : "↻"}
    </button>
  </div>

  {#if loading && runs.length === 0}
    <div class="empty">Loading…</div>
  {:else if runs.length === 0}
    <div class="empty">No runs yet. Hit ▶ Run to create one.</div>
  {:else}
    <ul class="run-list">
      {#each runs as run (run.id)}
        <li>
          <button class="run-item" onclick={() => onSelect(run)}>
            <div class="run-row1">
              <span class="run-time">{fmtTime(run.timestamp)}</span>
              <span class="run-tokens mono">
                {run.total_tokens}/{run.llm_total_tokens}
              </span>
            </div>
            <div class="run-input">{preview(run.user_input, 80)}</div>
            <div class="run-response">{preview(run.final_response, 80)}</div>
            <div class="run-meta mono">
              {run.design_name} · {run.model}
            </div>
          </button>
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .history {
    background: white;
    border: 1px solid var(--line);
    border-radius: 12px;
    overflow: hidden;
    display: flex;
    flex-direction: column;
    min-width: 280px;
    max-width: 360px;
  }
  .history-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 10px 14px;
    border-bottom: 1px solid var(--line);
    background: #fbfaf5;
  }
  .btn-icon {
    width: 24px;
    height: 24px;
    border: none;
    background: transparent;
    color: var(--muted);
    font-size: 14px;
    border-radius: 4px;
    cursor: pointer;
  }
  .btn-icon:hover:not(:disabled) {
    background: var(--primary-soft);
    color: var(--primary);
  }
  .btn-icon:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }
  .empty {
    padding: 24px 16px;
    text-align: center;
    color: var(--muted);
    font-size: 13px;
  }
  .run-list {
    list-style: none;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    max-height: 70vh;
  }
  .run-item {
    width: 100%;
    text-align: left;
    background: transparent;
    border: none;
    border-bottom: 1px solid var(--line-soft);
    padding: 10px 14px;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    gap: 3px;
    color: var(--text);
    font-family: inherit;
  }
  .run-item:hover {
    background: var(--primary-soft);
  }
  .run-item:last-child {
    border-bottom: none;
  }
  .run-row1 {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 8px;
  }
  .run-time {
    font-family: "JetBrains Mono", monospace;
    font-size: 11px;
    color: var(--muted);
  }
  .run-tokens {
    font-size: 11px;
    color: var(--primary);
  }
  .run-input {
    font-size: 13px;
    font-weight: 500;
    color: var(--text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .run-response {
    font-size: 12px;
    color: var(--text-mid);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .run-meta {
    font-size: 10.5px;
    color: var(--muted);
    margin-top: 2px;
  }
</style>