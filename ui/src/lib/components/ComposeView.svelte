<script lang="ts">
  import { onMount } from "svelte";
  import type { Design, Slot, SlotKind } from "../types";
  import SlotCard from "./SlotCard.svelte";

  interface Props {
    design: Design;
    onChange: (next: Design) => void;
    onRun: () => void;
    running: boolean;
  }

  let { design, onChange, onRun, running }: Props = $props();

  function updateSlot(idx: number, next: Slot) {
    // Preserve the existing `_uid` if the caller didn't pass one —
    // we don't want renaming a slot to mint a new identity (that
    // would tear down the DOM and lose focus mid-typing).
    const prevUid = design.slots[idx]._uid;
    const slots = [...design.slots];
    slots[idx] = next._uid ? next : { ...next, _uid: prevUid };
    onChange({ ...design, slots });
  }

  function removeSlot(idx: number) {
    const slots = design.slots.filter((_, i) => i !== idx);
    onChange({ ...design, slots });
  }

  function addSlot(kind: SlotKind) {
    const id = makeId(kind, design.slots);
    const budget = defaultBudget(kind);
    const baseSlot: Slot = {
      id,
      type: kind,
      budget,
      position: defaultPosition(kind, design.slots.length),
      tools: [],
      writing_tools: [],
      _uid: genUid(),
    };
    if (kind === "tools") baseSlot.tools = [];
    if (kind === "user") baseSlot.position = "last";
    onChange({ ...design, slots: [...design.slots, baseSlot] });
  }

  function makeId(kind: SlotKind, existing: Slot[]): string {
    const base = kind === "http_api" ? "live-data" : kind;
    let candidate = base;
    let n = 2;
    while (existing.some((s) => s.id === candidate)) {
      candidate = `${base}-${n}`;
      n += 1;
    }
    return candidate;
  }

  /// Stable per-slot identity used as the `{#each}` key. Generated
  /// once per slot (on creation or load) and never reassigned —
  /// survives id edits and reorders, so the DOM (including focused
  /// inputs) stays put across those changes.
  ///
  /// Note: backfill for loaded-from-YAML slots happens in the parent
  /// (App.svelte.openDesign / loadDesignByPath), not in a `$effect`
  /// here. Doing it in an effect would cause one extra render where
  /// slots have undefined keys → Svelte rebuilds the DOM tree.
  function genUid(): string {
    if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
      return crypto.randomUUID();
    }
    return `uid-${Math.random().toString(36).slice(2)}-${Date.now().toString(36)}`;
  }

  function defaultBudget(kind: SlotKind): number {
    switch (kind) {
      case "rules":
        return 1000;
      case "skills":
        return 1500;
      case "tools":
        return 2000;
      case "http_api":
        return 2000;
      case "history":
        return 2000;
      case "user":
        return 200;
    }
  }

  function defaultPosition(kind: SlotKind, index: number): Slot["position"] {
    if (kind === "rules") return "anchor";
    if (kind === "user") return "last";
    return index === 0 ? "after" : "after";
  }

  // Budget summary
  const totalBudget = $derived(design.slots.reduce((sum, s) => sum + s.budget, 0));
  const allIds = $derived(design.slots.map((s) => s.id));

  const toolCount = $derived(
    design.slots
      .filter((s) => s.type === "tools")
      .reduce((sum, s) => sum + ((s.tools ?? []).length), 0),
  );
  const httpApiCount = $derived(design.slots.filter((s) => s.type === "http_api").length);

  // ---- Drag-to-reorder (Pointer Events) -----------------------------
  // Tauri uses Microsoft Edge's WebView2 on Windows, where the
  // HTML5 drag-and-drop API is unreliable — handlers fire
  // intermittently and the native drag image is invisible. The
  // fix is to bypass the HTML5 DnD API entirely and drive the
  // reorder from `pointerdown` / `pointermove` / `pointerup`,
  // using `setPointerCapture` so the gesture keeps tracking even
  // after the pointer leaves the handle element.
  //
  // State:
  //   dragging = null when idle; { sourceIdx, sourceY, currentIdx }
  //   once the pointer is captured. `currentIdx` updates live as the
  //   pointer moves between slot wrappers.
  let dragging = $state<{
    sourceIdx: number;
    sourceY: number;
    currentIdx: number;
  } | null>(null);

  // Click-vs-drag threshold — short click on the handle is
  // ignored (no reorder, no scroll). 6 px matches what most native
  // list reorder widgets ship with.
  const DRAG_THRESHOLD_PX = 6;

  /// Reset visual state and release the captured pointer.
  function endDrag() {
    dragging = null;
  }

  /// Hit-test: figure out which slot's middle the pointer Y is
  /// currently sitting between. Returns the insertion *target*
  /// index in the SOURCE-removed space, which we adjust in
  /// `commitDrag` to land at the correct final index.
  function hitTestSlotIndex(clientY: number): number | null {
    const wrappers = Array.from(
      document.querySelectorAll<HTMLElement>(".canvas-body .slot-wrapper"),
    );
    if (wrappers.length === 0) return null;
    for (let i = 0; i < wrappers.length; i++) {
      const rect = wrappers[i].getBoundingClientRect();
      // Slot wrapper top → middle = insert before slot i; below
      // middle → insert after slot i. Use middle as the divider
      // so half the slot is "before" and half is "after".
      const midY = rect.top + rect.height / 2;
      if (clientY < midY) {
        return i;
      }
    }
    return wrappers.length - 1;
  }

  function onHandlePointerDown(idx: number, e: PointerEvent) {
    // Only react to left-click / primary touch / pen stroke.
    if (e.button !== 0 && e.pointerType === "mouse") return;
    e.preventDefault();
    e.stopPropagation();
    const target = e.currentTarget as HTMLElement;
    target.setPointerCapture(e.pointerId);
    dragging = {
      sourceIdx: idx,
      sourceY: e.clientY,
      currentIdx: idx,
    };

    // Wire the move + up listeners ONCE on the window so the
    // gesture tracks even if the pointer leaves the handle.
    window.addEventListener("pointermove", onWindowPointerMove);
    window.addEventListener("pointerup", onWindowPointerUp, { once: true });
    window.addEventListener("pointercancel", onWindowPointerCancel, { once: true });
  }

  function onWindowPointerMove(e: PointerEvent) {
    if (!dragging) return;
    const dy = e.clientY - dragging.sourceY;
    if (Math.abs(dy) < DRAG_THRESHOLD_PX && dragging.currentIdx === dragging.sourceIdx) {
      return;
    }
    const hit = hitTestSlotIndex(e.clientY);
    if (hit !== null && hit !== dragging.currentIdx) {
      dragging = { ...dragging, currentIdx: hit };
    }
  }

  function onWindowPointerUp(_e: PointerEvent) {
    commitDrag();
  }
  function onWindowPointerCancel(_e: PointerEvent) {
    endDrag();
  }

  function commitDrag() {
    if (!dragging) return;
    const src = dragging.sourceIdx;
    const tgt = dragging.currentIdx;
    if (src !== tgt) {
      const slots = [...design.slots];
      const [moved] = slots.splice(src, 1);
      // After removal, the slot that was at `tgt` shifted left; adjust.
      const insertAt = src < tgt ? tgt - 1 : tgt;
      slots.splice(insertAt, 0, moved);
      onChange({ ...design, slots });
    }
    endDrag();
    cleanupWindowListeners();
  }

  function cleanupWindowListeners() {
    window.removeEventListener("pointermove", onWindowPointerMove);
    window.removeEventListener("pointerup", onWindowPointerUp);
    window.removeEventListener("pointercancel", onWindowPointerCancel);
  }

  onMount(() => {
    return () => {
      // Always drop listeners when the component is unmounted so
      // a stale pointermove handler doesn't fire after navigating
      // away from the Compose tab.
      cleanupWindowListeners();
    };
  });
</script>

<div class="compose">
  <div class="canvas">
    <div class="canvas-header">
      <div class="title-block">
        <span class="eyebrow">Compose · slot canvas</span>
        <h2 class="serif">{design.name}</h2>
      </div>
      <div class="canvas-actions">
        <button class="btn btn-primary" onclick={onRun} disabled={running}>
          {running ? "Running..." : "▶ Run Turn"}
        </button>
      </div>
    </div>

    <div class="canvas-body">
      {#each design.slots as slot, idx (slot._uid)}
        <div
          class="slot-wrapper"
          class:dragging={dragging !== null && dragging.sourceIdx === idx}
          class:drop-target={dragging !== null && dragging.currentIdx === idx && dragging.sourceIdx !== idx}
          role="listitem"
        >
          <SlotCard
            {slot}
            {allIds}
            index={idx}
            onChange={(next) => updateSlot(idx, next)}
            onRemove={() => removeSlot(idx)}
            onDragHandleDown={(e) => onHandlePointerDown(idx, e)}
          />
        </div>
      {/each}

      <div class="add-slot">
        <span class="label">+ add slot</span>
        {#each ["rules", "skills", "tools", "http_api", "history", "user"] as kind}
          <button class="add-btn" onclick={() => addSlot(kind as SlotKind)}>
            {kind}
          </button>
        {/each}
      </div>
    </div>
  </div>

  <aside class="sidebar">
    <div class="panel">
      <div class="panel-title eyebrow">Context Budget</div>
      <div class="big-num">
        <span class="serif">{totalBudget.toLocaleString()}</span>
        <span class="muted"> / {design.context_window.toLocaleString()}</span>
      </div>
      <div class="muted small">sum of slot budgets</div>
      <div class="bar">
        <div
          class="bar-fill"
          style:width={`${Math.min(100, (totalBudget / design.context_window) * 100)}%`}
        ></div>
      </div>
    </div>

    <div class="panel">
      <div class="panel-title eyebrow">Design</div>
      <div class="stat-row">
        <span class="key">model</span>
        <span class="val mono">{design.model}</span>
      </div>
      <div class="stat-row">
        <span class="key">slots</span>
        <span class="val mono">{design.slots.length}</span>
      </div>
      <div class="stat-row">
        <span class="key">tools bound</span>
        <span class="val mono">{toolCount}</span>
      </div>
      <div class="stat-row">
        <span class="key">http-api slots</span>
        <span class="val mono">{httpApiCount}</span>
      </div>
    </div>

    <div class="panel">
      <div class="panel-title eyebrow">Drag to reorder</div>
      <p class="muted small">
        Slots assemble top-to-bottom. <span class="mono">position: last</span>
        always renders the user message at the bottom regardless of array order.
      </p>
    </div>
  </aside>
</div>

<style>
  .compose {
    display: flex;
    /* Take full remaining space from the .compose-wrap parent —
       App.svelte owns overflow-hidden on .compose-wrap. */
    flex: 1;
    min-height: 0;
    gap: 18px;
    padding: 20px;
    overflow: hidden;
  }
  .canvas {
    flex: 1;
    min-height: 0;
    background: white;
    border: 1px solid var(--line);
    border-radius: 14px;
    overflow: hidden;
    display: flex;
    flex-direction: column;
  }
  .canvas-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 16px 22px;
    border-bottom: 1px solid var(--line);
    background: #fbfaf5;
    flex-shrink: 0;
  }
  .title-block h2 {
    font-size: 22px;
    margin-top: 4px;
  }
  .canvas-body {
    /* Flex: 1 inside .canvas (a flex column). min-height: 0 is the
       standard incantation that lets a flex child actually shrink
       so its overflow-y: auto kicks in when the slot list is
       taller than the available height. */
    padding: 16px 22px;
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    background: linear-gradient(180deg, #fbfaf5 0%, #f7f5f0 100%);
  }
  .slot-wrapper {
    margin-bottom: 14px;
    position: relative;
    border: 2px solid transparent;
    border-radius: 12px;
    transition: border-color 0.1s ease, background-color 0.1s ease;
  }
  .slot-wrapper-inner {
    /* No-op now — just a grouping element so we can filter the
       dragstart event by closest drag-handle. */
  }
  .slot-wrapper.dragging {
    opacity: 0.55;
    cursor: grabbing;
  }
  .slot-wrapper.drop-target {
    /* Show a clear insertion affordance on the slot we'd land on. */
    border-color: var(--primary);
    background: var(--primary-soft);
  }
  .slot-wrapper.drop-target::after {
    content: "";
    position: absolute;
    left: 8px;
    right: 8px;
    top: -2px;
    height: 3px;
    border-radius: 2px;
    background: var(--primary);
    box-shadow: 0 0 8px rgba(47, 111, 94, 0.45);
  }
  .add-slot {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    padding: 14px;
    margin-top: 8px;
    background: white;
    border: 1px dashed var(--line);
    border-radius: 10px;
  }
  .add-slot .label {
    color: var(--muted);
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    margin-right: 6px;
  }
  .add-btn {
    padding: 4px 10px;
    border: 1px solid var(--line);
    background: white;
    color: var(--text-mid);
    border-radius: 5px;
    font-family: "JetBrains Mono", monospace;
    font-size: 11px;
  }
  .add-btn:hover {
    border-color: var(--primary-mid);
    color: var(--primary);
  }
  .sidebar {
    width: 280px;
    flex-shrink: 0;
    display: flex;
    flex-direction: column;
    gap: 16px;
    overflow-y: auto;
    min-height: 0;
  }
  .panel {
    background: white;
    border: 1px solid var(--line);
    border-radius: 12px;
    padding: 16px;
  }
  .panel-title {
    margin-bottom: 12px;
  }
  .big-num {
    font-size: 22px;
    margin-bottom: 4px;
    color: var(--primary);
  }
  .big-num .muted {
    font-size: 13px;
  }
  .bar {
    margin-top: 10px;
    height: 5px;
    background: rgba(47, 111, 94, 0.15);
    border-radius: 3px;
    overflow: hidden;
  }
  .bar-fill {
    height: 100%;
    background: var(--primary);
  }
  .stat-row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 5px 0;
    font-size: 12.5px;
    border-bottom: 1px dashed var(--line-soft);
  }
  .stat-row:last-child {
    border-bottom: none;
  }
  .stat-row .key {
    color: var(--muted);
  }
  .stat-row .val {
    color: var(--text);
  }
  .small {
    font-size: 12px;
    line-height: 1.5;
  }
</style>