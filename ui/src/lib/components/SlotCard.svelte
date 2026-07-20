<script lang="ts">
  import type { Slot } from "../types";

  interface Props {
    slot: Slot;
    /** All slot IDs in the design — used for duplicate detection. */
    allIds: string[];
    onChange: (next: Slot) => void;
    onRemove: () => void;
    /** Position in the assembly order (0-based), for the visual slot index. */
    index: number;
    /** Fired on pointerdown over the dedicated `⋮⋮` drag handle. */
    onDragHandleDown?: (e: PointerEvent) => void;
  }

  let { slot, allIds, onChange, onRemove, index: _index, onDragHandleDown }: Props = $props();

  // Local copy of the budget string for the input — we parse on change.
  let budgetInput = $state(slot.budget.toString());

  function updateBudget(v: string) {
    budgetInput = v;
    const n = parseInt(v, 10);
    if (!isNaN(n) && n >= 0) {
      onChange({ ...slot, budget: n });
    }
  }

  function updateStrategyKind(kind: Slot["strategy"] extends infer S ? S extends { kind: infer K } ? K : never : never) {
    // Build a default strategy object for the chosen kind.
    const newStrategy: Slot["strategy"] = (
      kind === "fixed" ? { kind: "fixed", elasticity: 5 } :
      kind === "rolling" ? { kind: "rolling", n: 3 } :
      kind === "priority" ? { kind: "priority" } :
      kind === "summary" ? { kind: "summary" } :
      null
    ) as Slot["strategy"];
    onChange({ ...slot, strategy: newStrategy });
  }

  function clearStrategy() {
    onChange({ ...slot, strategy: undefined });
  }

  let isDuplicate = $derived(
    allIds.filter((id) => id === slot.id).length > 1
  );
</script>

<div class="slot" class:duplicate={isDuplicate} style:--slot-color={`var(--slot-${slot.type === "http_api" ? "httpapi" : slot.type})`}>
  <div class="header">
    <!--
      Dedicated drag handle. We drive the reorder from
      `pointerdown` instead of HTML5 drag events because
      WebView2 (Tauri's renderer on Windows) has flaky
      support for the HTML5 DnD API. The handle is the only
      place that listens for pointerdown — clicks anywhere
      else (input, textarea, selects, remove button) stay
      editable.
    -->
    <span
      class="drag"
      data-drag-handle="true"
      role="button"
      tabindex="0"
      title="drag to reorder"
      aria-label="drag handle"
      onpointerdown={onDragHandleDown}
    >⋮⋮</span>
    <input
      class="name-input"
      type="text"
      draggable="false"
      value={slot.id}
      oninput={(e) => onChange({ ...slot, id: (e.target as HTMLInputElement).value })}
    />
    <span class="type-badge mono">{slot.type}</span>
    <button class="remove" draggable="false" onclick={onRemove} title="Remove slot">×</button>
  </div>

  <textarea
    class="content"
    rows={3}
    placeholder="(empty)"
    draggable="false"
    value={slot.content ?? ""}
    oninput={(e) => onChange({ ...slot, content: (e.target as HTMLTextAreaElement).value })}
  ></textarea>

  <div class="footer">
    <span class="label">budget</span>
    <input
      class="budget-input mono"
      type="number"
      min="0"
      step="100"
      draggable="false"
      value={budgetInput}
      oninput={(e) => updateBudget((e.target as HTMLInputElement).value)}
    />
    <span class="label">pos</span>
    <select
      class="pos-select"
      draggable="false"
      value={slot.position}
      onchange={(e) => onChange({ ...slot, position: (e.target as HTMLSelectElement).value as Slot["position"] })}
    >
      <option value="anchor">anchor</option>
      <option value="after">after</option>
      <option value="dynamic">dynamic</option>
      <option value="last">last</option>
    </select>
    <span class="label">strategy</span>
    <select
      class="strategy-select"
      draggable="false"
      value={slot.strategy?.kind ?? ""}
      onchange={(e) => {
        const v = (e.target as HTMLSelectElement).value;
        if (v === "") clearStrategy();
        else updateStrategyKind(v as any);
      }}
    >
      <option value="">(none)</option>
      <option value="fixed">fixed ±%</option>
      <option value="priority">priority</option>
      <option value="rolling">rolling N</option>
      <option value="summary">summary</option>
    </select>
    {#if slot.strategy?.kind === "fixed"}
      <input
        class="strategy-param mono"
        type="number"
        min="0"
        max="100"
        draggable="false"
        value={slot.strategy.elasticity}
        title="elasticity %"
        oninput={(e) => onChange({ ...slot, strategy: { kind: "fixed", elasticity: parseInt((e.target as HTMLInputElement).value) || 0 } })}
      />
    {:else if slot.strategy?.kind === "rolling"}
      <input
        class="strategy-param mono"
        type="number"
        min="1"
        draggable="false"
        value={slot.strategy.n}
        title="keep N items"
        oninput={(e) => onChange({ ...slot, strategy: { kind: "rolling", n: parseInt((e.target as HTMLInputElement).value) || 1 } })}
      />
    {/if}
  </div>

  {#if isDuplicate}
    <div class="warning mono">duplicate slot id — should be unique</div>
  {/if}
  {#if slot.type === "http_api" && slot.writing_tools.length === 0}
    <div class="warning mono">no writing_tools — tools have no place to land</div>
  {/if}
</div>

<style>
  .slot {
    background: white;
    border: 1px solid var(--line);
    border-radius: 10px;
    position: relative;
    overflow: hidden;
    transition: all 0.15s;
  }
  .slot:hover {
    border-color: var(--primary-mid);
    box-shadow: 0 2px 8px rgba(47, 111, 94, 0.06);
  }
  .slot::before {
    content: "";
    position: absolute;
    left: 0; top: 0; bottom: 0;
    width: 3px;
    background: var(--slot-color);
  }
  .slot.duplicate {
    border-color: var(--accent-danger);
  }
  .header {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 10px 14px 10px 18px;
    border-bottom: 1px solid var(--line-soft);
  }
  .drag {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 32px;
    height: 28px;
    margin: -8px 0 -8px -8px;
    color: #a39c87;
    font-size: 16px;
    letter-spacing: -3px;
    cursor: grab;
    user-select: none;
    border-radius: 6px;
    flex-shrink: 0;
    background: rgba(0, 0, 0, 0.025);
    transition: background-color 0.1s ease, color 0.1s ease;
    touch-action: none;
  }
  .drag:hover {
    background: var(--primary-soft);
    color: var(--primary);
  }
  .drag:active {
    cursor: grabbing;
    background: var(--primary-mid);
    color: white;
  }
  .name-input {
    flex: 1;
    border: none;
    background: transparent;
    font-weight: 600;
    font-size: 14px;
    outline: none;
    color: var(--text);
  }
  .name-input:focus {
    background: var(--primary-soft);
    border-radius: 4px;
  }
  .type-badge {
    font-size: 10.5px;
    color: var(--muted);
    background: var(--line-soft);
    padding: 2px 7px;
    border-radius: 4px;
    letter-spacing: 0.02em;
  }
  .remove {
    width: 24px;
    height: 24px;
    border: none;
    background: transparent;
    color: var(--muted);
    font-size: 16px;
    border-radius: 4px;
    line-height: 1;
  }
  .remove:hover {
    color: var(--accent-danger);
    background: var(--accent-danger-soft);
  }
  .content {
    width: 100%;
    border: none;
    padding: 10px 14px 10px 18px;
    font-family: inherit;
    font-size: 13px;
    color: var(--text-mid);
    resize: vertical;
    min-height: 36px;
    outline: none;
    background: transparent;
  }
  .content:focus {
    background: var(--primary-soft);
  }
  .footer {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    padding: 8px 14px 8px 18px;
    border-top: 1px solid var(--line-soft);
    background: #fbfaf5;
    font-size: 11.5px;
  }
  .label {
    color: var(--muted);
    text-transform: lowercase;
    letter-spacing: 0.02em;
    margin-right: 2px;
  }
  .budget-input,
  .strategy-param {
    width: 70px;
    padding: 3px 6px;
    border: 1px solid var(--line);
    background: white;
    border-radius: 4px;
    color: var(--text);
    outline: none;
  }
  .budget-input:focus,
  .strategy-param:focus {
    border-color: var(--primary-mid);
  }
  .pos-select,
  .strategy-select {
    padding: 3px 6px;
    border: 1px solid var(--line);
    background: white;
    border-radius: 4px;
    color: var(--text);
    outline: none;
  }
  .warning {
    padding: 6px 14px 6px 18px;
    background: var(--accent-warn-soft);
    color: var(--accent-warn);
    font-size: 11px;
  }
</style>