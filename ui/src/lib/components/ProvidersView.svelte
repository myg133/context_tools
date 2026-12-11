<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import type {
    ApiKeyInput,
    ConnectionProbe,
    ProviderConfigView,
    ProviderDraft,
    ProviderView,
  } from "../types";

  interface Props {
    config: ProviderConfigView | null;
    /// Set when the file exists but could not be parsed. Editing is
    /// disabled in that state: seeding an empty draft list would
    /// overwrite the user's broken-but-recoverable file.
    loadError: string | null;
    /// Called after a successful save with the refreshed view.
    onSaved: (view: ProviderConfigView) => void;
    /// Re-read the file (e.g. after editing it by hand).
    onRefresh: () => void;
  }

  let { config, loadError, onSaved, onRefresh }: Props = $props();

  type KeyMode = "plain" | "env" | "none";

  /// Editable mirror of one `ProviderView`.
  ///
  /// `keyValue` / `envName` start empty and `keyDirty` starts false, so
  /// "the user did not touch the key" is representable — that case
  /// saves `{ mode: "keep" }` and the backend copies the stored value
  /// verbatim. The mask is never submitted as a value.
  interface Draft {
    _uid: string;
    name: string;
    base_url: string;
    models: string[];
    defaultModel: string;
    keyMode: KeyMode;
    originalKeyMode: KeyMode;
    keyValue: string;
    envName: string;
    keyDirty: boolean;
    masked: string | null;
    hasSavedKey: boolean;
    conflict: boolean;
  }

  let drafts = $state<Draft[]>([]);
  let defaultProvider = $state<string>("");
  let activeUid = $state<string | null>(null);
  let saving = $state(false);
  let testing = $state(false);
  let errorMsg = $state<string | null>(null);
  let savedMsg = $state<string | null>(null);
  let fieldErrors = $state<Record<string, { name?: string; base_url?: string }>>({});
  let probe = $state<ConnectionProbe | null>(null);
  let probeError = $state<string | null>(null);

  function genUid(): string {
    if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
      return crypto.randomUUID();
    }
    return `uid-${Math.random().toString(36).slice(2)}-${Date.now().toString(36)}`;
  }

  function toDraft(p: ProviderView): Draft {
    const mode: KeyMode =
      p.key_mode === "env" ? "env" : p.key_mode === "none" ? "none" : "plain";
    return {
      _uid: genUid(),
      name: p.name,
      base_url: p.base_url,
      models: [...p.models],
      defaultModel: p.default_model ?? "",
      keyMode: mode,
      originalKeyMode: mode,
      keyValue: "",
      envName: p.api_key_env ?? "",
      keyDirty: false,
      masked: p.api_key_masked,
      hasSavedKey: p.has_api_key,
      conflict: p.key_mode === "conflict",
    };
  }

  /// View object the drafts were last seeded from. Deliberately a plain
  /// (non-reactive) variable: the effect below must depend on `config`
  /// **only**.
  ///
  /// Regression note (REQ-003): an earlier version had `seed()` read
  /// `drafts` (`drafts.length > 0 ? drafts[0]._uid : null`). Because
  /// `seed()` is called from an `$effect`, that read registered `drafts`
  /// as a dependency of the very effect that rewrites it — so the first
  /// `drafts.push(...)` (the "＋ 新增 provider" click) re-triggered the
  /// seed, Svelte hit `effect_update_depth_exceeded`, and the click
  /// appeared to do nothing. Keep every `drafts` read out of this
  /// effect's call graph.
  let seededFrom: ProviderConfigView | null = null;

  /// Re-seed whenever the parent hands us a (new) view — after a load,
  /// a save, or a refresh.
  $effect(() => {
    if (config && config !== seededFrom) {
      seededFrom = config;
      seed(config);
    }
  });

  function seed(view: ProviderConfigView) {
    // Local first: reading the reactive `drafts` here would make this
    // function (and its caller's effect) depend on the list it resets.
    const next = view.providers.map(toDraft);
    drafts = next;
    defaultProvider = view.default_provider ?? "";
    activeUid = next.length > 0 ? next[0]._uid : null;
    fieldErrors = {};
    errorMsg = null;
    probe = null;
    probeError = null;
    // `savedMsg` is intentionally left alone: a save triggers this
    // re-seed, and the confirmation must survive it.
  }

  let activeDraft = $derived(drafts.find((d) => d._uid === activeUid) ?? null);

  function selectProvider(uid: string) {
    activeUid = uid;
    probe = null;
    probeError = null;
  }

  function addProvider() {
    const uid = genUid();
    drafts.push({
      _uid: uid,
      name: "",
      base_url: "",
      models: [],
      defaultModel: "",
      keyMode: "none",
      originalKeyMode: "none",
      keyValue: "",
      envName: "",
      keyDirty: false,
      masked: null,
      hasSavedKey: false,
      conflict: false,
    });
    activeUid = uid;
    savedMsg = null;
  }

  function removeProvider(draft: Draft) {
    const idx = drafts.findIndex((d) => d._uid === draft._uid);
    if (idx < 0) return;
    drafts.splice(idx, 1);
    if (defaultProvider === draft.name) defaultProvider = "";
    if (activeUid === draft._uid) {
      activeUid = drafts.length > 0 ? drafts[0]._uid : null;
    }
    savedMsg = null;
  }

  function setKeyMode(draft: Draft, mode: KeyMode) {
    if (draft.keyMode === mode) return;
    draft.keyMode = mode;
    // A mode switch is an explicit credential decision.
    draft.keyDirty = true;
  }

  function markKeyDirty() {
    if (activeDraft) activeDraft.keyDirty = true;
  }

  function addModel(draft: Draft) {
    draft.models.push("");
  }

  function removeModel(draft: Draft, index: number) {
    const removed = draft.models[index];
    draft.models.splice(index, 1);
    if (draft.defaultModel === removed) draft.defaultModel = "";
  }

  /// The `api_key` field of the save payload.
  function apiKeyPayload(draft: Draft): ApiKeyInput {
    if (!draft.keyDirty) return { mode: "keep" };
    if (draft.keyMode === "env") {
      const variable = draft.envName.trim();
      return variable ? { mode: "env", variable } : { mode: "none" };
    }
    if (draft.keyMode === "none") return { mode: "none" };
    const value = draft.keyValue.trim();
    return value ? { mode: "plain", value } : { mode: "none" };
  }

  function toProviderDraft(draft: Draft): ProviderDraft {
    return {
      name: draft.name.trim(),
      base_url: draft.base_url.trim(),
      default_model: draft.defaultModel.trim() ? draft.defaultModel.trim() : null,
      models: draft.models.map((m) => m.trim()).filter((m) => m.length > 0),
      api_key: apiKeyPayload(draft),
    };
  }

  /// Client-side pre-check for field-level feedback. The backend
  /// validates again (and is authoritative).
  function validate(): boolean {
    const errors: Record<string, { name?: string; base_url?: string }> = {};
    const seen = new Set<string>();
    for (const draft of drafts) {
      const name = draft.name.trim();
      const entry: { name?: string; base_url?: string } = {};
      if (!name) {
        entry.name = "name 不能为空";
      } else if (seen.has(name)) {
        entry.name = `name「${name}」重复，必须唯一`;
      } else {
        seen.add(name);
      }
      if (!draft.base_url.trim()) entry.base_url = "base_url 不能为空";
      if (entry.name || entry.base_url) errors[draft._uid] = entry;
    }
    fieldErrors = errors;
    return Object.keys(errors).length === 0;
  }

  async function saveAll() {
    errorMsg = null;
    savedMsg = null;
    if (loadError) {
      errorMsg = "当前配置文件无法解析，请先修复或重新读取后再保存";
      return;
    }
    if (!validate()) {
      const firstUid = Object.keys(fieldErrors)[0];
      if (firstUid) activeUid = firstUid;
      errorMsg = "校验未通过，未写入文件";
      return;
    }
    saving = true;
    try {
      // A default that no longer matches any name (e.g. the user renamed
      // the provider) is sent as "unset" instead of failing the save.
      const names = drafts.map((d) => d.name.trim());
      const view = await invoke<ProviderConfigView>("save_provider_config", {
        request: {
          default_provider: names.includes(defaultProvider.trim())
            ? defaultProvider.trim()
            : null,
          providers: drafts.map(toProviderDraft),
        },
      });
      // Adopt the refreshed view first, then confirm — the parent's
      // update re-seeds the drafts.
      onSaved(view);
      savedMsg = `已保存到 ${view.path}`;
    } catch (e) {
      errorMsg = `保存失败：${e}`;
    } finally {
      saving = false;
    }
  }

  async function testConnection(draft: Draft) {
    testing = true;
    probe = null;
    probeError = null;
    try {
      probe = await invoke<ConnectionProbe>("test_provider_connection", {
        request: { provider: toProviderDraft(draft), timeout_ms: 10_000 },
      });
    } catch (e) {
      // A credential/config error (e.g. unset api_key_env) lands here —
      // it is distinct from the four probe outcomes.
      probeError = `${e}`;
    } finally {
      testing = false;
    }
  }

  function probeLabel(result: ConnectionProbe): string {
    switch (result.result) {
      case "success":
        return result.model_count === null
          ? "连接成功"
          : `连接成功 · 可列出 ${result.model_count} 个 model`;
      case "auth_failed":
        return `鉴权失败（HTTP ${result.status}）— key 无效或权限不足`;
      case "endpoint_unavailable":
        return `无法通过 /models 验证（HTTP ${result.status}）— 该端点可能未实现 /models，这不代表配置错误`;
      case "network_error":
        return `连接失败：${result.message}`;
    }
  }

  function probeTone(result: ConnectionProbe): string {
    switch (result.result) {
      case "success":
        return "ok";
      case "auth_failed":
        return "bad";
      default:
        return "warn";
    }
  }

  function keyModeHint(draft: Draft): string {
    if (draft.hasSavedKey && !draft.keyDirty && draft.keyMode === "plain") {
      return `已保存：${draft.masked ?? "••••"} — 留空表示不修改`;
    }
    if (draft.keyDirty && draft.keyMode === "plain" && !draft.keyValue.trim()) {
      return "留空保存将清除已保存的 key";
    }
    return "以明文保存在 ~/.ct/config.toml（该文件不进版本控制）";
  }

  let configPath = $derived(config?.path ?? "~/.ct/config.toml");
  let configExists = $derived(config?.exists ?? false);
</script>

<div class="providers">
  <header class="head">
    <div class="head-left">
      <h2 class="serif">Providers</h2>
      <p class="muted small">
        配置文件 <span class="mono">{configPath}</span>
        {#if !configExists}<span class="pill">尚未创建</span>{/if}
      </p>
    </div>
    <div class="head-right">
      <button class="btn" onclick={onRefresh} title="重新读取配置文件">↻ 重新读取</button>
      <button class="btn" disabled={!!loadError} onclick={addProvider}>＋ 新增 provider</button>
      <button
        class="btn btn-primary"
        disabled={saving || drafts.length === 0 || !!loadError}
        onclick={saveAll}
      >
        {saving ? "保存中…" : "💾 保存"}
      </button>
    </div>
  </header>

  {#if errorMsg}
    <div class="bar error mono">{errorMsg}</div>
  {/if}
  {#if savedMsg}
    <div class="bar ok mono">{savedMsg}</div>
  {/if}

  {#if loadError}
    <div class="empty">
      <p class="serif">配置文件无法解析</p>
      <p class="muted small mono">{loadError}</p>
      <p class="muted small">
        为避免把你手写的文件覆盖成空配置，此页面在解析失败期间禁止保存。
        修好文件后点「重新读取」。
      </p>
      <button class="btn" onclick={onRefresh}>↻ 重新读取</button>
    </div>
  {:else if drafts.length === 0}
    <div class="empty">
      <p class="serif">还没有配置任何 provider</p>
      <p class="muted small">
        新增一个 provider（name / base_url / models），保存后 CLI 与桌面端都会读到同一份配置。
      </p>
      <button class="btn btn-primary" onclick={addProvider}>＋ 新增 provider</button>
    </div>
  {:else}
    <div class="cols">
      <aside class="list">
        <label class="default-row">
          <span class="cfg-key">默认 provider</span>
          <select class="mono" bind:value={defaultProvider}>
            <option value="">（取第一个）</option>
            {#each drafts as d (d._uid)}
              <option value={d.name.trim() || d._uid}>{d.name.trim() || "（未命名）"}</option>
            {/each}
          </select>
        </label>
        {#each drafts as d (d._uid)}
          <button
            class="item"
            class:active={d._uid === activeUid}
            onclick={() => selectProvider(d._uid)}
          >
            <span class="item-name mono">{d.name.trim() || "（未命名）"}</span>
            <span class="item-url mono">{d.base_url.trim() || "—"}</span>
            <span class="item-meta">
              {d.models.length} model(s)
              {#if d.hasSavedKey && !d.keyDirty}· key 已保存{/if}
              {#if d.conflict}· ⚠ key 冲突{/if}
            </span>
          </button>
        {/each}
      </aside>

      <section class="form">
        {#if activeDraft}
          {@const d = activeDraft}
          {@const err = fieldErrors[d._uid] ?? {}}
          <div class="field-grid">
            <label class="field">
              <span class="cfg-key">name</span>
              <input
                class="mono"
                class:invalid={!!err.name}
                type="text"
                bind:value={d.name}
                placeholder="deepseek"
              />
              {#if err.name}<span class="field-error">{err.name}</span>{/if}
            </label>

            <label class="field">
              <span class="cfg-key">base_url</span>
              <input
                class="mono"
                class:invalid={!!err.base_url}
                type="text"
                bind:value={d.base_url}
                placeholder="https://api.deepseek.com/v1"
              />
              {#if err.base_url}<span class="field-error">{err.base_url}</span>{/if}
            </label>

            <div class="field full">
              <span class="cfg-key">api key</span>
              <div class="key-modes">
                <button
                  class="seg"
                  class:active={d.keyMode === "plain"}
                  onclick={() => setKeyMode(d, "plain")}
                >明文</button>
                <button
                  class="seg"
                  class:active={d.keyMode === "env"}
                  onclick={() => setKeyMode(d, "env")}
                >引用环境变量</button>
                <button
                  class="seg"
                  class:active={d.keyMode === "none"}
                  onclick={() => setKeyMode(d, "none")}
                >不需要</button>
              </div>

              {#if d.conflict}
                <span class="field-error">
                  配置里同时设置了 api_key 与 api_key_env —— 请二选一后保存
                </span>
              {/if}

              {#if d.keyMode === "plain"}
                <input
                  class="mono"
                  type="password"
                  autocomplete="off"
                  bind:value={d.keyValue}
                  oninput={markKeyDirty}
                  placeholder={d.hasSavedKey && !d.keyDirty
                    ? `${d.masked ?? "••••"}（已保存，留空即不修改）`
                    : "sk-..."}
                />
                <span class="hint">{keyModeHint(d)}</span>
                {#if d.hasSavedKey && !d.keyDirty}
                  <span class="masked mono">当前：{d.masked ?? "••••"}</span>
                {/if}
              {:else if d.keyMode === "env"}
                <input
                  class="mono"
                  type="text"
                  autocomplete="off"
                  bind:value={d.envName}
                  oninput={markKeyDirty}
                  placeholder="DEEPSEEK_API_KEY"
                />
                <span class="hint">
                  只保存变量名；运行时读取该环境变量。变量不存在会明确报错（不会回退）。
                </span>
              {:else}
                <span class="hint">不发送 Authorization 头 —— 适用于无需鉴权的本地端点。</span>
              {/if}
            </div>

            <div class="field full">
              <span class="cfg-key">models</span>
              <div class="model-rows">
                {#each d.models as _m, i (i)}
                  <div class="model-row">
                    <input class="mono" type="text" bind:value={d.models[i]} placeholder="model id" />
                    <button class="btn tiny" onclick={() => removeModel(d, i)} title="删除该 model">✕</button>
                  </div>
                {/each}
                <button class="btn tiny" onclick={() => addModel(d)}>＋ 添加 model</button>
              </div>
              <span class="hint">为空时该 provider 允许自由输入 model。</span>
            </div>

            <label class="field full">
              <span class="cfg-key">default_model</span>
              {#if d.models.filter((m) => m.trim()).length > 0}
                <select class="mono" bind:value={d.defaultModel}>
                  <option value="">（未设置 — 取 models[0]）</option>
                  {#each d.models as m, i (i)}
                    {#if m.trim()}<option value={m.trim()}>{m.trim()}</option>{/if}
                  {/each}
                </select>
              {:else}
                <input class="mono" type="text" bind:value={d.defaultModel} placeholder="未设置则取 models[0]" />
              {/if}
            </label>
          </div>

          <div class="form-actions">
            <button class="btn" disabled={testing} onclick={() => testConnection(d)}>
              {testing ? "测试中…" : "🔌 测试连接"}
            </button>
            <button class="btn danger" onclick={() => removeProvider(d)}>删除此 provider</button>
          </div>

          {#if probeError}
            <div class="bar bad mono">配置问题：{probeError}</div>
          {:else if probe}
            <div class="bar {probeTone(probe)} mono">{probeLabel(probe)}</div>
          {/if}
        {/if}
      </section>
    </div>
  {/if}
</div>

<style>
  .providers {
    display: flex;
    flex-direction: column;
    height: 100%;
    overflow: hidden;
  }
  .head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 16px;
    padding: 14px 20px;
    border-bottom: 1px solid var(--line);
    background: #fbfaf5;
  }
  .head h2 {
    margin: 0 0 4px;
    font-size: 17px;
    font-weight: 500;
  }
  .head-right {
    display: flex;
    gap: 8px;
  }
  .small {
    font-size: 11.5px;
  }
  .pill {
    margin-left: 6px;
    padding: 1px 6px;
    border-radius: 999px;
    background: var(--accent-warn-soft);
    color: var(--accent-warn);
    font-size: 10.5px;
  }
  .bar {
    padding: 8px 20px;
    font-size: 11.5px;
    border-bottom: 1px solid var(--line);
  }
  .bar.error {
    background: var(--accent-danger-soft);
    color: var(--accent-danger);
  }
  .bar.ok {
    background: var(--primary-soft);
    color: var(--primary);
  }
  .bar.bad {
    background: var(--accent-danger-soft);
    color: var(--accent-danger);
  }
  .bar.warn {
    background: var(--accent-warn-soft);
    color: var(--accent-warn);
  }
  .empty {
    padding: 40px 20px;
    text-align: center;
  }
  .cols {
    display: grid;
    grid-template-columns: 260px 1fr;
    flex: 1;
    min-height: 0;
    overflow: hidden;
  }
  .list {
    border-right: 1px solid var(--line);
    padding: 12px;
    overflow-y: auto;
    background: #fdfcf8;
  }
  .default-row {
    display: block;
    margin-bottom: 12px;
  }
  .default-row .cfg-key {
    display: block;
    margin-bottom: 4px;
  }
  .default-row select {
    width: 100%;
    padding: 4px 6px;
    border: 1px solid var(--line);
    border-radius: 4px;
    background: white;
    font-size: 11.5px;
  }
  .item {
    display: flex;
    flex-direction: column;
    gap: 2px;
    width: 100%;
    text-align: left;
    padding: 8px 10px;
    margin-bottom: 6px;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    cursor: pointer;
  }
  .item:hover {
    background: white;
    border-color: var(--line);
  }
  .item.active {
    background: white;
    border-color: var(--primary-mid);
  }
  .item-name {
    font-size: 12.5px;
    color: var(--text);
  }
  .item-url {
    font-size: 10.5px;
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .item-meta {
    font-size: 10.5px;
    color: var(--muted);
  }
  .form {
    padding: 16px 20px;
    overflow-y: auto;
  }
  .field-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 14px 20px;
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }
  .field.full {
    grid-column: 1 / -1;
  }
  .field input[type="text"],
  .field input[type="password"],
  .field select {
    padding: 5px 8px;
    border: 1px solid var(--line);
    border-radius: 4px;
    background: white;
    font-size: 11.5px;
    outline: none;
  }
  .field input:focus,
  .field select:focus {
    border-color: var(--primary-mid);
  }
  .field input.invalid {
    border-color: var(--accent-danger);
  }
  .field-error {
    color: var(--accent-danger);
    font-size: 11px;
  }
  .hint {
    color: var(--muted);
    font-size: 10.5px;
  }
  .masked {
    font-size: 11px;
    color: var(--text-mid);
  }
  .key-modes {
    display: flex;
    gap: 6px;
  }
  .seg {
    padding: 3px 10px;
    border: 1px solid var(--line);
    border-radius: 999px;
    background: white;
    color: var(--muted);
    font-size: 11px;
    cursor: pointer;
  }
  .seg.active {
    border-color: var(--primary-mid);
    background: var(--primary-soft);
    color: var(--primary);
  }
  .model-rows {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .model-row {
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .model-row input {
    flex: 1;
    padding: 4px 8px;
    border: 1px solid var(--line);
    border-radius: 4px;
    background: white;
    font-size: 11.5px;
    outline: none;
  }
  .btn.tiny {
    padding: 2px 8px;
    font-size: 11px;
  }
  .btn.danger {
    color: var(--accent-danger);
    border-color: var(--accent-danger);
  }
  .form-actions {
    display: flex;
    gap: 8px;
    margin-top: 18px;
    padding-top: 14px;
    border-top: 1px solid var(--line-soft);
  }
</style>
