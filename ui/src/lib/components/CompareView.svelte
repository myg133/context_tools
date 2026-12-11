<script lang="ts">
  import { invoke, Channel } from "@tauri-apps/api/core";
  import type { Trace, TraceEvent, CompareEvent, CompareSide } from "../types";
  import StepRow from "./StepRow.svelte";

  interface Props {
    /// Provider name from ~/.ct/config.toml (empty = resolve from the
    /// config file / env / default).
    provider: string;
    /// "This run only" overrides — empty means "use the config".
    apiKey: string;
    baseUrl: string;
    /** Currently loaded design path; used as default for the LEFT arm. */
    defaultLeftDesign: string | null;
    defaultLeftModel: string;
    /** Whether the run config currently uses mock tools. */
    useMock: boolean;
    mockResponsesJson: string;
  }

  let {
    provider,
    apiKey,
    baseUrl,
    defaultLeftDesign,
    defaultLeftModel,
    useMock,
    mockResponsesJson,
  }: Props = $props();

  // Arm configuration. Each arm holds its own design path +
  // model. Defaults come from the active design when present.
  let leftDesignPath = $state<string | null>(defaultLeftDesign);
  let rightDesignPath = $state<string | null>(null);
  let leftModel = $state(defaultLeftModel);
  let rightModel = $state("");
  let userInput = $state("");

  // Per-arm trace and mirror of the streaming state.
  let leftTrace = $state<Trace | null>(null);
  let rightTrace = $state<Trace | null>(null);
  let leftStreamingStep = $state<number | null>(null);
  let leftStreamingContent = $state("");
  let rightStreamingStep = $state<number | null>(null);
  let rightStreamingContent = $state("");
  let running = $state(false);
  let errorMsg = $state<string | null>(null);

  // Final summary stats.
  let summary = $state<{
    leftTokens: number;
    rightTokens: number;
    leftLlmTokens: number;
    rightLlmTokens: number;
    leftStepCount: number;
    rightStepCount: number;
    leftElapsedMs: number;
    rightElapsedMs: number;
    changedSlots: string[];
    finalSame: boolean | null;
    // Token dimension — provider-reported counters per arm.
    leftPromptTokens: number;
    rightPromptTokens: number;
    leftCompletionTokens: number;
    rightCompletionTokens: number;
    // Slot level token estimate + budget, per arm.
    slotUsage: {
      id: string;
      leftTokens: number;
      rightTokens: number;
      leftBudget: number;
      rightBudget: number;
    }[];
  } | null>(null);

  $effect(() => {
    // Sync the LEFT arm's design path with whatever design is active
    // in the rest of the app — most users will compare "current
    // design vs some variant".
    if (defaultLeftDesign && !leftDesignPath) {
      leftDesignPath = defaultLeftDesign;
    }
    if (defaultLeftModel) {
      leftModel = defaultLeftModel;
    }
  });

  async function runCompare() {
    if (!leftDesignPath || !rightDesignPath) {
      errorMsg = "Set both left and right design paths to compare.";
      return;
    }
    if (!userInput.trim()) {
      errorMsg = "Type a user message to compare against.";
      return;
    }
    errorMsg = null;
    running = true;
    summary = null;
    leftTrace = null;
    rightTrace = null;
    leftStreamingStep = null;
    leftStreamingContent = "";
    rightStreamingStep = null;
    rightStreamingContent = "";

    const mockResponses = useMock
      ? safeParseJson(mockResponsesJson)
      : {};

    const channel = new Channel<CompareEvent>();
    channel.onmessage = (evt: CompareEvent) => {
      switch (evt.type) {
        case "update": {
          applyCompareUpdate(evt.side, evt.event);
          break;
        }
        case "complete": {
          leftTrace = evt.left;
          rightTrace = evt.right;
          summary = computeSummary(evt.left, evt.right, evt.left_elapsed_ms, evt.right_elapsed_ms);
          leftStreamingStep = null;
          leftStreamingContent = "";
          rightStreamingStep = null;
          rightStreamingContent = "";
          break;
        }
        case "error": {
          errorMsg = `compare failed: ${evt.message}`;
          break;
        }
      }
    };

    try {
      await invoke("run_compare_stream", {
        args: {
          left: {
            design_path: leftDesignPath,
            model: leftModel,
            mock: useMock,
            mock_responses: mockResponses,
            timeout_ms: 120_000,
          },
          right: {
            design_path: rightDesignPath,
            model: rightModel,
            mock: useMock,
            mock_responses: mockResponses,
            timeout_ms: 120_000,
          },
          turn: userInput.trim(),
          history: [],
          provider: provider || null,
          base_url: baseUrl.trim() || null,
          api_key: apiKey.trim() || null,
          max_steps: 8,
        },
        onEvent: channel,
      });
    } catch (e) {
      errorMsg = `compare abort: ${e}`;
    } finally {
      running = false;
    }
  }

  /// Mirror the per-arm `streamingTrace` machinery of TraceView.
  /// Each CompareEvent::Update carries a TraceEvent; we forward it
  /// to the same streaming state machine but tagged by side.
  function applyCompareUpdate(side: CompareSide, evt: TraceEvent) {
    const target = side === "left" ? "L" : "R";
    switch (evt.type) {
      case "assembled": {
        const trace: Trace = side === "left"
          ? (leftTrace ?? newShell(evt.slots, evt.total_tokens, evt.llm_total_tokens))
          : (rightTrace ?? newShell(evt.slots, evt.total_tokens, evt.llm_total_tokens));
        if (side === "left") leftTrace = trace;
        else rightTrace = trace;
        break;
      }
      case "step_start": {
        if (evt.kind === "model_synthesis") {
          if (side === "left") {
            leftStreamingStep = evt.step_index;
            leftStreamingContent = "";
          } else {
            rightStreamingStep = evt.step_index;
            rightStreamingContent = "";
          }
        }
        break;
      }
      case "step_chunk": {
        if (side === "left" && leftStreamingStep === evt.step_index) {
          leftStreamingContent += evt.delta;
        }
        if (side === "right" && rightStreamingStep === evt.step_index) {
          rightStreamingContent += evt.delta;
        }
        break;
      }
      case "step_end": {
        const cur = side === "left" ? leftTrace : rightTrace;
        if (cur) {
          const existing = cur.steps.findIndex((s) => s.step_index === evt.step_index);
          const next = [...cur.steps];
          if (existing >= 0) next[existing] = evt.step;
          else next.push(evt.step);
          if (side === "left") leftTrace = { ...cur, steps: next };
          else rightTrace = { ...cur, steps: next };
        }
        if (evt.step.kind === "model_synthesis") {
          if (side === "left") {
            leftStreamingStep = null;
            leftStreamingContent = "";
          } else {
            rightStreamingStep = null;
            rightStreamingContent = "";
          }
        }
        break;
      }
      case "complete": {
        // Set, but don't wipe streaming state — the dedicated
        // CompareEvent::Complete handles final wiring a moment later.
        if (side === "left") leftTrace = evt.trace;
        else rightTrace = evt.trace;
        break;
      }
      case "error": {
        errorMsg = `${target}: ${evt.message}`;
        break;
      }
    }
  }

  function newShell(
    slots: any[],
    totalTokens: number,
    llmTokens: number,
  ): Trace {
    return {
      design: "",
      model: "",
      turn_number: 1,
      timestamp: new Date().toISOString(),
      user_input: userInput,
      slots: slots as any,
      steps: [],
      total_tokens: totalTokens,
      llm_total_tokens: llmTokens,
      context_window: 0,
      utilization: 0,
      warnings: [],
    } as Trace;
  }

  function computeSummary(
    left: Trace,
    right: Trace,
    leftElapsedMs: number,
    rightElapsedMs: number,
  ) {
    const leftSlots = new Map(left.slots.map((s) => [s.id, s.content]));
    const rightSlots = new Map(right.slots.map((s) => [s.id, s.content]));
    const allIds = new Set<string>();
    for (const id of leftSlots.keys()) allIds.add(id);
    for (const id of rightSlots.keys()) allIds.add(id);
    const changedSlots = [...allIds].filter(
      (id) => leftSlots.get(id) !== rightSlots.get(id),
    );
    let finalSame: boolean | null = null;
    const leftResp = extractFinalResponse(left);
    const rightResp = extractFinalResponse(right);
    if (leftResp !== null && rightResp !== null) {
      finalSame = leftResp === rightResp;
    }
    // Token dimension: the provider's counters per arm, plus the slot
    // level token estimate / budget — that is where a budget change
    // shows up.
    const sumStepTokens = (t: Trace, key: "prompt_tokens" | "completion_tokens") =>
      t.steps.reduce((acc, s) => acc + (s[key] ?? 0), 0);
    const slotIds = [
      ...new Set([...left.slots.map((s) => s.id), ...right.slots.map((s) => s.id)]),
    ].sort();
    const slotUsage = slotIds.map((id) => {
      const l = left.slots.find((s) => s.id === id);
      const r = right.slots.find((s) => s.id === id);
      return {
        id,
        leftTokens: l?.token_estimate ?? 0,
        rightTokens: r?.token_estimate ?? 0,
        leftBudget: l?.budget ?? 0,
        rightBudget: r?.budget ?? 0,
      };
    });
    return {
      leftTokens: left.total_tokens,
      rightTokens: right.total_tokens,
      leftLlmTokens: left.llm_total_tokens,
      rightLlmTokens: right.llm_total_tokens,
      leftStepCount: left.steps.length,
      rightStepCount: right.steps.length,
      leftElapsedMs,
      rightElapsedMs,
      changedSlots,
      finalSame,
      leftPromptTokens: sumStepTokens(left, "prompt_tokens"),
      rightPromptTokens: sumStepTokens(right, "prompt_tokens"),
      leftCompletionTokens: sumStepTokens(left, "completion_tokens"),
      rightCompletionTokens: sumStepTokens(right, "completion_tokens"),
      slotUsage,
    };
  }

  function extractFinalResponse(t: Trace): string | null {
    for (let i = t.steps.length - 1; i >= 0; i--) {
      const s = t.steps[i];
      // The Rust side flattens `StepDetails` into the step, so the
      // discriminator and the content sit at the top level.
      if (s.kind === "model_synthesis" && s.details_kind === "model_synthesis") {
        return s.content ?? null;
      }
    }
    return null;
  }

  function safeParseJson(s: string): Record<string, string> {
    try {
      const v = JSON.parse(s || "{}");
      if (v && typeof v === "object") return v as Record<string, string>;
    } catch {
      // ignore; UI surfaces an error separately
    }
    return {};
  }
</script>

<div class="compare-view">
  <!-- Configuration bar -->
  <div class="config-bar">
    <div class="arm-card">
      <div class="arm-title">Left (A)</div>
      <input class="mono arm-path" type="text" bind:value={leftDesignPath} placeholder="design path A" />
      <input class="mono arm-model" type="text" bind:value={leftModel} placeholder="model override" />
    </div>
    <div class="arm-card">
      <div class="arm-title">Right (B)</div>
      <input class="mono arm-path" type="text" bind:value={rightDesignPath} placeholder="design path B" />
      <input class="mono arm-model" type="text" bind:value={rightModel} placeholder="model override" />
    </div>
    <div class="arm-card grow">
      <div class="arm-title">User input</div>
      <input
        class="arm-input"
        type="text"
        bind:value={userInput}
        onkeydown={(e) => e.key === "Enter" && runCompare()}
        placeholder="Ask both variants…"
      />
    </div>
    <div class="arm-card run-cell">
      <button class="btn btn-primary" disabled={running} onclick={runCompare}>
        {running ? "Comparing…" : "▶ Compare"}
      </button>
    </div>
  </div>

  {#if errorMsg}
    <div class="error mono">⚠ {errorMsg}</div>
  {/if}

  <!-- Side-by-side traces -->
  <div class="panes">
    <section class="pane">
      <header class="pane-header">
        <span class="eyebrow">Left (A)</span>
        {#if leftTrace}
          <span class="mono">{leftTrace.steps.length} step{leftTrace.steps.length === 1 ? "" : "s"}</span>
        {/if}
      </header>
      <div class="pane-body">
        {#if !leftTrace}
          <div class="pane-empty muted">Trace appears here.</div>
        {:else}
          {#if leftTrace.slots.length > 0}
            <div class="pane-slots">
              <div class="eyebrow slots-title">Assembled context</div>
              {#each leftTrace.slots as s (s.id)}
                <div class="slot-line">{s.id} <span class="muted">· {s.token_estimate} tok</span></div>
              {/each}
            </div>
          {/if}
          {#if leftTrace.steps.length > 0}
            <div class="pane-steps">
              <div class="eyebrow slots-title">Steps</div>
              <div class="steps">
                {#each leftTrace.steps as step (step.step_index)}
                  <StepRow
                    {step}
                    streamingContent={leftStreamingStep === step.step_index ? leftStreamingContent : undefined}
                    streamingActive={leftStreamingStep === step.step_index}
                  />
                {/each}
              </div>
            </div>
          {/if}
        {/if}
      </div>
    </section>

    <section class="pane">
      <header class="pane-header">
        <span class="eyebrow">Right (B)</span>
        {#if rightTrace}
          <span class="mono">{rightTrace.steps.length} step{rightTrace.steps.length === 1 ? "" : "s"}</span>
        {/if}
      </header>
      <div class="pane-body">
        {#if !rightTrace}
          <div class="pane-empty muted">Trace appears here.</div>
        {:else}
          {#if rightTrace.slots.length > 0}
            <div class="pane-slots">
              <div class="eyebrow slots-title">Assembled context</div>
              {#each rightTrace.slots as s (s.id)}
                <div class="slot-line">{s.id} <span class="muted">· {s.token_estimate} tok</span></div>
              {/each}
            </div>
          {/if}
          {#if rightTrace.steps.length > 0}
            <div class="pane-steps">
              <div class="eyebrow slots-title">Steps</div>
              <div class="steps">
                {#each rightTrace.steps as step (step.step_index)}
                  <StepRow
                    {step}
                    streamingContent={rightStreamingStep === step.step_index ? rightStreamingContent : undefined}
                    streamingActive={rightStreamingStep === step.step_index}
                  />
                {/each}
              </div>
            </div>
          {/if}
        {/if}
      </div>
    </section>
  </div>

  <!-- Footer summary -->
  {#if summary}
    <div class="summary">
      <div class="summary-title serif">Summary</div>
      <div class="summary-grid">
        <div class="summary-cell">
          <div class="summary-key">Total tokens</div>
          <div class="summary-val mono">{summary.leftTokens} vs {summary.rightTokens}</div>
        </div>
        <div class="summary-cell">
          <div class="summary-key">LLM tokens</div>
          <div class="summary-val mono">{summary.leftLlmTokens} vs {summary.rightLlmTokens}</div>
        </div>
        <div class="summary-cell">
          <div class="summary-key">Steps</div>
          <div class="summary-val mono">{summary.leftStepCount} vs {summary.rightStepCount}</div>
        </div>
        <div class="summary-cell">
          <div class="summary-key">Elapsed</div>
          <div class="summary-val mono">
            {(summary.leftElapsedMs / 1000).toFixed(2)}s vs {(summary.rightElapsedMs / 1000).toFixed(2)}s
          </div>
        </div>
        <div class="summary-cell">
          <div class="summary-key">Changed slots</div>
          <div class="summary-val mono">
            {summary.changedSlots.length === 0 ? "none" : summary.changedSlots.length}
            {#if summary.changedSlots.length > 0}
              <span class="muted">· {summary.changedSlots.join(", ")}</span>
            {/if}
          </div>
        </div>
        <div class="summary-cell">
          <div class="summary-key">Final response</div>
          <div class="summary-val">
            {#if summary.finalSame === true}
              <span class="badge ok">identical</span>
            {:else if summary.finalSame === false}
              <span class="badge diff">differs</span>
            {:else}
              <span class="badge muted">?</span>
            {/if}
          </div>
        </div>
      </div>

      <!-- Token dimension: what the two arms spent their tokens on,
           and how a budget change moved the numbers. -->
      <div class="token-dim">
        <div class="eyebrow slots-title">Token usage</div>
        <div class="token-grid">
          <div class="token-cell">
            <div class="summary-key">prompt tokens</div>
            <div class="summary-val mono">
              {summary.leftPromptTokens} vs {summary.rightPromptTokens}
            </div>
          </div>
          <div class="token-cell">
            <div class="summary-key">completion tokens</div>
            <div class="summary-val mono">
              {summary.leftCompletionTokens} vs {summary.rightCompletionTokens}
            </div>
          </div>
        </div>
        {#if summary.slotUsage.length > 0}
          <div class="slot-tokens">
            {#each summary.slotUsage as slot (slot.id)}
              {@const delta = slot.rightTokens - slot.leftTokens}
              <div class="slot-token-row mono">
                <span class="slot-token-id">{slot.id}</span>
                <span>{slot.leftTokens} tok</span>
                <span class="muted">→</span>
                <span>{slot.rightTokens} tok</span>
                <span class="muted">budget {slot.leftBudget} → {slot.rightBudget}</span>
                <span class="delta" class:up={delta > 0} class:down={delta < 0}>
                  {delta > 0 ? "+" : ""}{delta}
                </span>
              </div>
            {/each}
          </div>
        {/if}
      </div>
    </div>
  {/if}
</div>

<style>
  .compare-view {
    display: flex;
    flex: 1;
    min-height: 0;
    flex-direction: column;
    overflow: hidden;
  }
  .config-bar {
    display: grid;
    grid-template-columns: 1.4fr 1.4fr 1.6fr auto;
    gap: 10px;
    padding: 14px 22px;
    background: white;
    border-bottom: 1px solid var(--line);
  }
  .arm-card {
    display: flex;
    flex-direction: column;
    gap: 4px;
    background: #fbfaf5;
    border: 1px solid var(--line);
    border-radius: 10px;
    padding: 8px 10px;
  }
  .arm-card.grow { grid-column: auto; }
  .run-cell {
    align-self: stretch;
    justify-content: center;
    border: 0;
    background: transparent;
    padding: 0;
    align-items: center;
  }
  .arm-title {
    font-size: 10.5px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--muted);
  }
  .arm-path, .arm-model, .arm-input {
    border: 1px solid var(--line);
    border-radius: 6px;
    padding: 4px 8px;
    font-family: "JetBrains Mono", monospace;
    font-size: 11.5px;
    background: white;
  }
  .arm-input {
    font-family: inherit;
    font-size: 13px;
  }
  .error {
    padding: 8px 22px;
    background: var(--accent-danger-soft);
    color: var(--accent-danger);
    font-size: 12px;
    border-bottom: 1px solid #f1d6d2;
  }
  .panes {
    flex: 1;
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 0;
    overflow: hidden;
  }
  .pane {
    display: flex;
    flex-direction: column;
    overflow: hidden;
    border-right: 1px solid var(--line-soft);
  }
  .pane:last-child { border-right: 0; }
  .pane-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 10px 18px;
    background: white;
    border-bottom: 1px solid var(--line-soft);
    font-size: 11.5px;
  }
  .pane-body {
    flex: 1;
    overflow-y: auto;
    padding: 12px 18px;
  }
  .pane-empty {
    height: 100%;
    display: flex;
    align-items: center;
    justify-content: center;
    color: var(--muted);
    font-size: 13px;
  }
  .pane-slots, .pane-steps {
    margin-bottom: 14px;
  }
  .slots-title {
    margin-bottom: 6px;
    color: var(--muted);
  }
  .slot-line {
    font-family: "JetBrains Mono", monospace;
    font-size: 11.5px;
    padding: 2px 0;
    color: var(--text-mid);
  }
  .steps {
    margin-left: 14px;
    border-left: 2px dashed var(--line);
    padding-left: 12px;
  }
  .summary {
    border-top: 1px solid var(--line);
    padding: 14px 22px;
    background: white;
  }
  .summary-title {
    font-size: 16px;
    margin-bottom: 8px;
  }
  .summary-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
    gap: 10px;
  }
  .summary-cell {
    background: #fbfaf5;
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 8px 10px;
  }
  .summary-key {
    font-size: 10.5px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--muted);
    margin-bottom: 3px;
  }
  .summary-val {
    font-size: 13px;
    color: var(--text);
  }
  .badge {
    display: inline-block;
    padding: 2px 8px;
    border-radius: 4px;
    font-family: "JetBrains Mono", monospace;
    font-size: 11px;
  }
  .badge.ok {
    background: var(--primary-soft);
    color: var(--primary);
  }
  .badge.diff {
    background: var(--accent-warn-soft, #fff2d8);
    color: #b97a1a;
  }
  .badge.muted {
    background: var(--line-soft);
    color: var(--muted);
  }
  .token-dim {
    margin-top: 12px;
    border-top: 1px solid var(--line-soft);
    padding-top: 10px;
  }
  .token-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
    gap: 10px;
    margin-bottom: 8px;
  }
  .token-cell {
    background: #fbfaf5;
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 6px 10px;
  }
  .slot-tokens {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .slot-token-row {
    display: flex;
    gap: 8px;
    align-items: baseline;
    font-size: 11.5px;
    color: var(--text-mid);
  }
  .slot-token-id {
    min-width: 130px;
    color: var(--text);
  }
  .delta {
    color: var(--muted);
  }
  .delta.up {
    color: #b97a1a;
  }
  .delta.down {
    color: #2f9e6e;
  }
</style>
