<script lang="ts">
  import type { Design, ProviderConfigView, Trace, TraceEvent } from "./lib/types";
  import ComposeView from "./lib/components/ComposeView.svelte";
  import TraceView from "./lib/components/TraceView.svelte";
  import ChatView from "./lib/components/ChatView.svelte";
  import CompareView from "./lib/components/CompareView.svelte";
  import UsageView from "./lib/components/UsageView.svelte";
  import ProvidersView from "./lib/components/ProvidersView.svelte";
  import HistoryPanel from "./lib/components/HistoryPanel.svelte";
  import { invoke, Channel } from "@tauri-apps/api/core";
  import { open, save } from "@tauri-apps/plugin-dialog";
  import { onMount } from "svelte";

  type Tab = "compose" | "chat" | "trace" | "compare" | "usage" | "providers";
  let activeTab = $state<Tab>("compose");

  // Design + trace state.
  let designPath = $state<string | null>(null);
  let design = $state<Design | null>(null);
  let trace = $state<Trace | null>(null);

  // History panel state.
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
  let history = $state<RunRecord[]>([]);
  let historyLoading = $state(false);
  let historyOpen = $state(false);

  // Turn input for the Compose view's "Run" button.
  let turnInput = $state("");

  // Run config — the *provider* comes from the persisted config file
  // (~/.ct/config.toml); the three `temp*` fields above the mock
  // toggle are explicit "this run only" overrides that are never
  // written back.
  let providerConfig = $state<ProviderConfigView | null>(null);
  let configErrorMsg = $state<string | null>(null);
  let selectedProviderName = $state("");
  let selectedModel = $state("");
  let advancedOpen = $state(false);
  let tempBaseUrl = $state("");
  let tempApiKey = $state("");
  let useMock = $state(true);
  let mockResponsesJson = $state('{"weather-api": "{\\"temp\\": 25, \\"condition\\": \\"sunny\\"}"}');

  let hasProviders = $derived((providerConfig?.providers.length ?? 0) > 0);
  let activeProvider = $derived(
    providerConfig?.providers.find((p) => p.name === selectedProviderName) ?? null,
  );

  onMount(refreshProviderConfig);

  /// Read the shared config file. A missing file is not an error — the
  /// Compose view then offers plain fields instead of dropdowns.
  async function refreshProviderConfig() {
    try {
      const view = await invoke<ProviderConfigView>("load_provider_config");
      configErrorMsg = null;
      applyProviderConfig(view);
    } catch (e) {
      providerConfig = null;
      configErrorMsg = `provider 配置读取失败：${e}`;
    }
  }

  /// Adopt a view (from load or from the Providers page after a save)
  /// and make sure the current selection still exists.
  function applyProviderConfig(view: ProviderConfigView) {
    providerConfig = view;
    const providers = view.providers;
    if (providers.length === 0) {
      selectedProviderName = "";
      selectedModel = "";
      return;
    }
    if (!providers.some((p) => p.name === selectedProviderName)) {
      selectedProviderName = view.default_provider ?? providers[0].name;
    }
    syncModelWithProvider();
  }

  /// Keep the model selection inside the active provider's list.
  function syncModelWithProvider() {
    const provider = providerConfig?.providers.find((p) => p.name === selectedProviderName);
    if (!provider) {
      selectedModel = "";
      return;
    }
    const candidates = [provider.default_model ?? "", ...provider.models].filter(
      (m) => m.length > 0,
    );
    if (!candidates.includes(selectedModel)) {
      selectedModel = candidates[0] ?? "";
    }
  }

  function onProviderPicked(name: string) {
    selectedProviderName = name;
    selectedModel = "";
    syncModelWithProvider();
  }

  // Status / errors.
  let running = $state(false);
  let errorMsg = $state<string | null>(null);
  let lastResponse = $state<string | null>(null);

  /// Streaming state. While a turn is running, these describe the
  /// synthesis step the LLM is currently emitting content for. The
  /// TraceView reads them to render a "typewriter" effect on the
  /// in-progress step.
  let streamingStepIndex = $state<number | null>(null);
  let streamingContent = $state("");
  /// Local mirror of `trace` updated incrementally as step_end /
  /// complete events arrive, so the user sees the step list grow
  /// during a long run.
  let streamingTrace = $state<Trace | null>(null);

  async function openDesign() {
    errorMsg = null;
    try {
      const selected = await open({
        multiple: false,
        filters: [{ name: "YAML", extensions: ["yaml", "yml"] }],
      });
      if (!selected) return;
      const path = selected as string;
      const d = await invoke<Design>("load_design", { path });
      designPath = path;
      design = withSlotUids(d);
    } catch (e) {
      errorMsg = `open design failed: ${e} — paste a path below instead`;
    }
  }

  async function openTrace() {
    errorMsg = null;
    try {
      const selected = await open({
        multiple: false,
        filters: [{ name: "JSON", extensions: ["json"] }],
      });
      if (!selected) return;
      const path = selected as string;
      const t = await invoke<Trace>("load_trace", { path });
      trace = t;
      activeTab = "trace";
    } catch (e) {
      errorMsg = `open trace failed: ${e} — paste a path below instead`;
    }
  }

  async function loadDesignByPath(path: string) {
    if (!path.trim()) return;
    errorMsg = null;
    try {
      const d = await invoke<Design>("load_design", { path });
      designPath = path;
      design = withSlotUids(d);
    } catch (e) {
      errorMsg = `load_design(${path}) failed: ${e}`;
    }
  }

  /// Normalize a loaded design so every slot has the full shape the
  /// rest of the UI expects. Two things go wrong on round-trip:
  ///
  /// 1. `_uid` doesn't exist (it's memory-only, never serialized).
  ///    Without it, the `{#each}` keyed by `_uid` would lose focus
  ///    on every keystroke into the title input.
  ///
  /// 2. `tools` and `writing_tools` arrays are `Vec<ToolSpec>` /
  ///    `Vec<String>` on the Rust side, both marked
  ///    `skip_serializing_if = "Vec::is_empty"`. So an empty
  ///    `tools: []` on a `type: tools` slot lands as JS
  ///    `slot.tools === undefined` after a save→load round trip —
  ///    and any code doing `slot.tools.length` (e.g. the
  ///    `toolCount` derived) then throws and breaks reactivity
  ///    for the whole ComposeView. Backfill to `[]` here so the
  ///    shape is consistent regardless of origin (new design, loaded
  ///    YAML, or a slot from elsewhere).
  function withSlotUids(d: Design): Design {
    return {
      ...d,
      slots: d.slots.map((s) => ({
        ...s,
        _uid: s._uid ?? genUid(),
        tools: s.tools ?? [],
        writing_tools: s.writing_tools ?? [],
      })),
    };
  }

  function genUid(): string {
    if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
      return crypto.randomUUID();
    }
    return `uid-${Math.random().toString(36).slice(2)}-${Date.now().toString(36)}`;
  }

  async function runTurn() {
    if (!design || !designPath) {
      errorMsg = "Open a design first";
      return;
    }
    errorMsg = null;
    running = true;
    lastResponse = null;
    streamingStepIndex = null;
    streamingContent = "";
    streamingTrace = null;
    activeTab = "trace";

    try {
      const mockResponses = useMock
        ? JSON.parse(mockResponsesJson || "{}")
        : {};

      // Build a Tauri Channel that receives TraceEvent updates while
      // the turn runs. The channel is passed as `on_event` to the
      // streaming command; events update streamingTrace + the
      // typewriter state.
      const channel = new Channel<TraceEvent>();
      channel.onmessage = (evt: TraceEvent) => {
        switch (evt.type) {
          case "assembled": {
            // First event — create a shell trace with the assembled
            // slots and no steps yet. We update as StepEnd events
            // arrive.
            streamingTrace = {
              design: design?.name ?? "",
              model: design?.model ?? "",
              turn_number: 1,
              timestamp: new Date().toISOString(),
              user_input: turnInput,
              slots: evt.slots,
              steps: [],
              total_tokens: evt.total_tokens,
              llm_total_tokens: evt.llm_total_tokens,
              context_window: design?.context_window ?? 0,
              utilization: evt.total_tokens / Math.max(1, design?.context_window ?? 1),
              warnings: [],
            };
            break;
          }
          case "step_start": {
            if (evt.kind === "model_synthesis") {
              streamingStepIndex = evt.step_index;
              streamingContent = "";
            }
            break;
          }
          case "step_chunk": {
            // Append delta to the live synthesis text.
            if (streamingStepIndex === evt.step_index) {
              streamingContent += evt.delta;
            }
            break;
          }
          case "step_end": {
            // Append the step to streamingTrace.steps. If it's the
            // synthesis step, freeze the streaming cursor.
            if (streamingTrace) {
              // If we already have a step at this index (rare),
              // replace; else append.
              const existing = streamingTrace.steps.findIndex(
                (s) => s.step_index === evt.step_index,
              );
              if (existing >= 0) {
                streamingTrace.steps[existing] = evt.step;
              } else {
                streamingTrace.steps.push(evt.step);
              }
              // Force reactivity — reassign the array.
              streamingTrace = {
                ...streamingTrace,
                steps: [...streamingTrace.steps],
              };
            }
            if (evt.step.kind === "model_synthesis") {
              streamingStepIndex = null;
              streamingContent = "";
            }
            break;
          }
          case "complete": {
            // The final, aggregated trace from the backend.
            trace = evt.trace;
            streamingTrace = null;
            streamingStepIndex = null;
            streamingContent = "";
            lastResponse = evt.trace.steps.length > 0
              ? extractFinalResponse(evt.trace)
              : "";
            break;
          }
          case "error": {
            errorMsg = `run failed: ${evt.message}`;
            break;
          }
        }
      };

      const result = await invoke<{ final_response: string; trace: Trace }>("run_turn_stream", {
        config: {
          design_path: designPath,
          turn: turnInput,
          history: [],
          provider: selectedProviderName || null,
          base_url: tempBaseUrl.trim() || null,
          api_key: tempApiKey.trim() || null,
          model: selectedModel,
          mock: useMock,
          mock_responses: mockResponses,
          max_steps: 8,
          timeout_ms: 120_000,
        },
        // The Channel is passed as `onEvent` to the Rust command.
        onEvent: channel,
      });

      // If `complete` event already arrived, this is a no-op refresh.
      lastResponse = result.final_response;
      trace = result.trace;
      // Refresh history in the background so the new run shows up.
      refreshHistory();
    } catch (e) {
      errorMsg = `run failed: ${e}`;
    } finally {
      running = false;
      streamingStepIndex = null;
      streamingContent = "";
    }
  }

  /// Pull the final assistant text out of a trace (last synthesis
  /// step). Mirrors what the Rust side does when computing
  /// `LoopResult::final_response`.
  function extractFinalResponse(t: Trace): string {
    for (let i = t.steps.length - 1; i >= 0; i--) {
      const s = t.steps[i];
      // The Rust side flattens `StepDetails` into the step, so the
      // discriminator and the content sit at the top level.
      if (s.kind === "model_synthesis" && s.details_kind === "model_synthesis") {
        return s.content ?? "";
      }
    }
    return "";
  }

  async function saveDesign() {
    if (!design) return;
    errorMsg = null;
    try {
      let path = designPath;
      // New designs (created via "New" or the empty-state button)
      // have no path yet — prompt the user to pick one.
      if (!path) {
        const selected = await save({
          filters: [{ name: "YAML", extensions: ["yaml", "yml"] }],
          defaultPath: "untitled.yaml",
        });
        if (!selected) return;
        path = selected;
      }
      await invoke("save_design", { path, design });
      designPath = path;
    } catch (e) {
      errorMsg = `save failed: ${e}`;
    }
  }

  /// Start a fresh in-memory design. Pre-seeds one minimal `rules`
  /// slot so the canvas isn't empty. Save will prompt for a path
  /// since there's no source file yet.
  function newDesign() {
    errorMsg = null;
    designPath = null;
    design = {
      name: "Untitled",
      model: selectedModel || "gpt-4o-mini",
      context_window: 128_000,
      slots: [
        {
          id: "rules",
          type: "rules",
          budget: 1000,
          position: "anchor",
          content: "You are a helpful assistant.",
          tools: [],
          writing_tools: [],
          _uid: crypto.randomUUID(),
        },
      ],
    };
    activeTab = "compose";
  }

  async function refreshHistory() {
    historyLoading = true;
    try {
      history = await invoke<RunRecord[]>("list_runs", { limit: 20 });
    } catch (e) {
      // Quiet failure — store may be unavailable (no .ct dir, etc.)
      // Don't surface this as an error since history is optional.
      console.warn("list_runs failed:", e);
      history = [];
    } finally {
      historyLoading = false;
    }
  }

  async function loadRunFromHistory(run: RunRecord) {
    errorMsg = null;
    try {
      const t = await invoke<Trace | null>("get_run", { id: run.id });
      if (t) {
        trace = t;
        streamingTrace = null;
        streamingStepIndex = null;
        streamingContent = "";
        activeTab = "trace";
        historyOpen = false;
      } else {
        errorMsg = `run ${run.id} not found in store`;
      }
    } catch (e) {
      errorMsg = `get_run(${run.id}) failed: ${e}`;
    }
  }
</script>

<div class="app">
  <header class="topbar">
    <div class="brand">
      <span class="brand-mark">◆</span>
      <span class="brand-name serif">Context Tools</span>
    </div>

    <nav class="tabs">
      <button
        class="tab"
        class:active={activeTab === "compose"}
        onclick={() => (activeTab = "compose")}
      >
        Compose
      </button>
      <button
        class="tab"
        class:active={activeTab === "chat"}
        onclick={() => (activeTab = "chat")}
      >
        Chat
      </button>
      <button
        class="tab"
        class:active={activeTab === "trace"}
        onclick={() => (activeTab = "trace")}
      >
        Trace {#if trace}<span class="badge">{(trace.steps ?? []).length}</span>{/if}
      </button>
      <button
        class="tab"
        class:active={activeTab === "compare"}
        onclick={() => (activeTab = "compare")}
      >
        Compare
      </button>
      <button
        class="tab"
        class:active={activeTab === "usage"}
        onclick={() => (activeTab = "usage")}
      >
        Usage
      </button>
      <button
        class="tab"
        class:active={activeTab === "providers"}
        onclick={() => {
          activeTab = "providers";
          refreshProviderConfig();
        }}
      >
        Providers
      </button>
    </nav>

    <div class="actions">
      <button class="btn" onclick={newDesign} title="Start a fresh design">✨ New</button>
      <button class="btn" onclick={openDesign}>📂 Open design</button>
      <button class="btn" onclick={openTrace}>📊 Open trace</button>
      <button
        class="btn"
        class:active={historyOpen}
        onclick={() => { historyOpen = !historyOpen; if (historyOpen) refreshHistory(); }}
        title="Toggle history panel"
      >
        🕘 History {#if history.length > 0}<span class="badge-mini">{history.length}</span>{/if}
      </button>
      {#if design}
        <button class="btn" onclick={saveDesign}>💾 Save</button>
      {/if}
    </div>
  </header>

  {#if errorMsg}
    <div class="error-bar mono">{errorMsg}</div>
  {/if}

  {#if lastResponse}
    <div class="response-bar">
      <span class="eyebrow">Last response</span>
      <span class="msg">{lastResponse}</span>
    </div>
  {/if}

  {#if historyOpen}
    <aside class="history-aside">
      <HistoryPanel
        runs={history}
        loading={historyLoading}
        onSelect={loadRunFromHistory}
        onRefresh={refreshHistory}
      />
    </aside>
  {/if}

  <main class="main">
    {#if activeTab === "compose"}
      {#if design}
        <div class="compose-wrap">
          <div class="run-panel">
            <input
              class="turn-input"
              type="text"
              placeholder="user turn input… (e.g. 上海今天天气怎么样？)"
              bind:value={turnInput}
              onkeydown={(e) => e.key === "Enter" && runTurn()}
            />
            <button class="btn btn-primary" disabled={running} onclick={runTurn}>
              {running ? "Running…" : "▶ Run"}
            </button>
          </div>

          <div class="run-config">
            {#if configErrorMsg}
              <p class="cfg-note error mono">{configErrorMsg}</p>
            {/if}

            {#if hasProviders}
              <label class="cfg-row">
                <span class="cfg-key">provider</span>
                <select
                  class="mono"
                  bind:value={selectedProviderName}
                  onchange={(e) => onProviderPicked((e.target as HTMLSelectElement).value)}
                >
                  {#each providerConfig?.providers ?? [] as p (p.name)}
                    <option value={p.name}>{p.name} · {p.base_url}</option>
                  {/each}
                </select>
              </label>
              <label class="cfg-row">
                <span class="cfg-key">model</span>
                {#if activeProvider && activeProvider.models.length > 0}
                  <select class="mono" bind:value={selectedModel}>
                    {#each activeProvider.models as m (m)}
                      <option value={m}>{m}</option>
                    {/each}
                  </select>
                {:else}
                  <input class="mono" type="text" bind:value={selectedModel} placeholder={design.model} />
                {/if}
              </label>
              <label class="cfg-row">
                <span class="cfg-key">mock tools</span>
                <input type="checkbox" bind:checked={useMock} />
              </label>
              <button class="cfg-toggle" onclick={() => (advancedOpen = !advancedOpen)}>
                {advancedOpen ? "▾" : "▸"} 高级覆盖 · 仅本次生效
              </button>

              {#if advancedOpen}
                <label class="cfg-row full">
                  <span class="cfg-key">base url 覆盖</span>
                  <input
                    class="mono"
                    type="text"
                    bind:value={tempBaseUrl}
                    placeholder={activeProvider?.base_url ?? "（跟随所选 provider）"}
                  />
                </label>
                <label class="cfg-row full">
                  <span class="cfg-key">api key 覆盖</span>
                  <input
                    class="mono"
                    type="password"
                    autocomplete="off"
                    bind:value={tempApiKey}
                    placeholder={activeProvider?.has_api_key || activeProvider?.key_mode === "env"
                      ? "（已由配置提供，留空即使用）"
                      : "（配置里没有 key，留空表示不带鉴权）"}
                  />
                </label>
                <p class="cfg-note">
                  以上覆盖只作用于本次运行，<strong>不会写回</strong> ~/.ct/config.toml。
                </p>
              {/if}
            {:else}
              <p class="cfg-note full">
                未配置 provider —— 使用下面的临时连接设置（本次运行有效）。
                到
                <button class="link" onclick={() => { activeTab = "providers"; refreshProviderConfig(); }}>
                  Providers
                </button>
                页可持久化。
              </p>
              <label class="cfg-row">
                <span class="cfg-key">base url</span>
                <input class="mono" type="text" bind:value={tempBaseUrl} placeholder="http://localhost:11434/v1" />
              </label>
              <label class="cfg-row">
                <span class="cfg-key">api key</span>
                <input
                  class="mono"
                  type="password"
                  autocomplete="off"
                  bind:value={tempApiKey}
                  placeholder="（无 key — 本地端点通常无需鉴权）"
                />
              </label>
              <label class="cfg-row">
                <span class="cfg-key">model</span>
                <input class="mono" type="text" bind:value={selectedModel} placeholder={design.model} />
              </label>
              <label class="cfg-row">
                <span class="cfg-key">mock tools</span>
                <input type="checkbox" bind:checked={useMock} />
              </label>
            {/if}

            {#if useMock}
              <label class="cfg-row full">
                <span class="cfg-key">mock responses (JSON)</span>
                <textarea
                  class="mono"
                  rows="2"
                  bind:value={mockResponsesJson}
                  placeholder={'e.g. {"weather-api": "{\\"temp\\": 25}"}'}
                ></textarea>
              </label>
            {/if}
          </div>

          <ComposeView
            {design}
            onChange={(d) => (design = d)}
            onRun={runTurn}
            {running}
          />
        </div>
      {:else}
        <div class="empty">
          <p class="serif">No design loaded</p>
          <p class="muted">Start from scratch, or open an existing design YAML.</p>
          <div class="empty-actions">
            <button class="btn btn-primary" onclick={newDesign}>✨ New design</button>
            <button class="btn" onclick={openDesign}>📂 Open design</button>
          </div>
          <div class="path-input">
            <span class="muted small">or paste a path:</span>
            <input
              class="mono"
              type="text"
              placeholder="C:\Users\you\designs\weather-agent.yaml"
              onkeydown={(e) => e.key === "Enter" && loadDesignByPath((e.target as HTMLInputElement).value)}
            />
            <button class="btn" onclick={(e) => {
              const input = (e.currentTarget as HTMLButtonElement).previousElementSibling as HTMLInputElement;
              loadDesignByPath(input.value);
            }}>Load</button>
          </div>
        </div>
      {/if}
    {:else if activeTab === "usage"}
      <UsageView />
    {:else if activeTab === "providers"}
      <ProvidersView
        config={providerConfig}
        loadError={configErrorMsg}
        onSaved={applyProviderConfig}
        onRefresh={refreshProviderConfig}
      />
    {:else if activeTab === "compare"}
      <CompareView
        provider={selectedProviderName}
        apiKey={tempApiKey}
        baseUrl={tempBaseUrl}
        defaultLeftDesign={designPath}
        defaultLeftModel={selectedModel || (design?.model ?? "")}
        {useMock}
        {mockResponsesJson}
      />
    {:else if activeTab === "chat"}
      <ChatView
        designPath={designPath}
        design={design}
        provider={selectedProviderName}
        apiKey={tempApiKey}
        baseUrl={tempBaseUrl}
        modelOverride={selectedModel}
        useMock={useMock}
        mockResponsesJson={mockResponsesJson}
        onSwitchToTrace={(t) => {
          trace = t;
          activeTab = "trace";
        }}
      />
    {:else}
      <TraceView
        trace={streamingTrace ?? trace}
        streamingStepIndex={streamingStepIndex}
        streamingContent={streamingContent}
      />
    {/if}
  </main>
</div>

<style>
  .app {
    display: flex;
    flex-direction: column;
    height: 100vh;
  }
  .topbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 14px 22px;
    background: white;
    border-bottom: 1px solid var(--line);
    gap: 24px;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .brand-mark {
    color: var(--primary);
    font-size: 22px;
  }
  .brand-name {
    font-size: 18px;
    color: var(--text);
  }
  .tabs {
    display: flex;
    gap: 2px;
    background: var(--bg);
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 2px;
  }
  .tab {
    padding: 6px 16px;
    border: none;
    background: transparent;
    border-radius: 6px;
    color: var(--muted);
    font-size: 13px;
    font-weight: 500;
  }
  .tab.active {
    background: white;
    color: var(--primary);
    box-shadow: 0 1px 3px rgba(0,0,0,0.06);
  }
  .actions {
    display: flex;
    gap: 8px;
  }
  .btn.active {
    background: var(--primary-soft);
    color: var(--primary);
    border-color: var(--primary-mid);
  }
  .badge-mini {
    margin-left: 6px;
    padding: 1px 6px;
    background: var(--primary);
    color: white;
    border-radius: 9px;
    font-size: 10px;
    font-weight: 600;
  }
  .history-aside {
    position: absolute;
    top: 64px;
    right: 16px;
    z-index: 100;
    box-shadow: 0 10px 30px -8px rgba(20, 23, 30, 0.18);
  }
  .badge {
    margin-left: 6px;
    padding: 1px 7px;
    background: var(--primary);
    color: white;
    border-radius: 10px;
    font-size: 11px;
    font-weight: 600;
  }
  .error-bar {
    background: var(--accent-danger-soft);
    color: var(--accent-danger);
    padding: 8px 22px;
    font-size: 12.5px;
    border-bottom: 1px solid var(--accent-danger);
  }
  .response-bar {
    background: var(--primary-soft);
    color: var(--text);
    padding: 10px 22px;
    border-bottom: 1px solid var(--primary-mid);
    display: flex;
    align-items: baseline;
    gap: 12px;
    font-size: 14px;
  }
  .response-bar .msg {
    flex: 1;
  }
  .main {
    flex: 1;
    overflow: hidden;
    display: flex;
    flex-direction: column;
  }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    height: 100%;
    gap: 14px;
    color: var(--muted);
  }
  .empty .serif {
    font-size: 24px;
    color: var(--text);
  }
  .empty-actions {
    display: flex;
    gap: 10px;
    margin-top: 4px;
  }
  .path-input {
    display: flex;
    gap: 8px;
    align-items: center;
    margin-top: 8px;
  }
  .path-input input {
    width: 380px;
    padding: 6px 10px;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: white;
    font-size: 12.5px;
    outline: none;
  }
  .path-input input:focus {
    border-color: var(--primary-mid);
  }
  .compose-wrap {
    display: flex;
    flex-direction: column;
    height: 100%;
    overflow: hidden;
  }
  .run-panel {
    display: flex;
    gap: 10px;
    padding: 14px 20px;
    background: white;
    border-bottom: 1px solid var(--line);
  }
  .turn-input {
    flex: 1;
    padding: 8px 12px;
    border: 1px solid var(--line);
    border-radius: 7px;
    font-size: 14px;
    outline: none;
  }
  .turn-input:focus {
    border-color: var(--primary-mid);
  }
  .run-config {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 8px 16px;
    padding: 12px 20px;
    background: #fbfaf5;
    border-bottom: 1px solid var(--line);
    font-size: 12px;
  }
  .cfg-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .cfg-row.full {
    grid-column: span 4;
  }
  .cfg-key {
    color: var(--muted);
    flex-shrink: 0;
  }
  .cfg-row input[type="text"],
  .cfg-row input[type="password"] {
    flex: 1;
    padding: 4px 8px;
    border: 1px solid var(--line);
    border-radius: 4px;
    background: white;
    font-size: 11.5px;
    outline: none;
  }
  .cfg-row input:focus {
    border-color: var(--primary-mid);
  }
  .cfg-row textarea {
    flex: 1;
    padding: 4px 8px;
    border: 1px solid var(--line);
    border-radius: 4px;
    background: white;
    font-size: 11.5px;
    outline: none;
    resize: vertical;
    font-family: "JetBrains Mono", monospace;
  }
  .cfg-row select {
    flex: 1;
    min-width: 0;
    padding: 4px 6px;
    border: 1px solid var(--line);
    border-radius: 4px;
    background: white;
    font-size: 11.5px;
    outline: none;
  }
  .cfg-note {
    grid-column: span 4;
    margin: 0;
    color: var(--muted);
    font-size: 11px;
    line-height: 1.5;
  }
  .cfg-note.full {
    grid-column: span 4;
  }
  .cfg-note.error {
    color: var(--accent-danger);
  }
  .cfg-toggle {
    justify-self: start;
    align-self: center;
    padding: 3px 10px;
    border: 1px dashed var(--line);
    border-radius: 999px;
    background: transparent;
    color: var(--muted);
    font-size: 11px;
    cursor: pointer;
  }
  .cfg-toggle:hover {
    color: var(--primary);
    border-color: var(--primary-mid);
  }
  .link {
    padding: 0;
    border: none;
    background: none;
    color: var(--primary);
    font-size: inherit;
    text-decoration: underline;
    cursor: pointer;
  }
</style>