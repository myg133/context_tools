<script lang="ts">
  import { invoke, Channel } from "@tauri-apps/api/core";
  import type { Trace, TraceEvent } from "../types";

  interface Props {
    designPath: string | null;
    design: { name: string; model: string; context_window: number } | null;
    /// Provider name from ~/.ct/config.toml (empty = resolve from the
    /// config file / env / default).
    provider: string;
    /// "This run only" overrides — empty means "use the config".
    apiKey: string;
    baseUrl: string;
    modelOverride: string;
    useMock: boolean;
    mockResponsesJson: string;
    onSwitchToTrace: (trace: Trace) => void;
  }

  let {
    designPath,
    design,
    provider,
    apiKey,
    baseUrl,
    modelOverride,
    useMock,
    mockResponsesJson,
    onSwitchToTrace,
  }: Props = $props();

  // Conversation sidebar state.
  interface ConversationSummary {
    id: number;
    design_path: string;
    title: string;
    created_at: string;
    updated_at: string;
    model: string;
    turn_count: number;
  }

  interface TurnRecord {
    id: number;
    conversation_id: number;
    role: "user" | "assistant" | string;
    content: string;
    turn_index: number;
    timestamp: string;
    trace_json: string | null;
  }

  let conversations = $state<ConversationSummary[]>([]);
  let activeConvId = $state<number | null>(null);
  let activeConvSummary = $state<ConversationSummary | null>(null);
  let turns = $state<TurnRecord[]>([]);
  let loadingConvs = $state(false);

  // Send-msg state.
  let input = $state("");
  let sending = $state(false);
  let errorMsg = $state<string | null>(null);

  // Streaming typewriter state mirroring TraceView's mechanics.
  /// Index of the in-progress assistant turn (matches a row in `turns`),
  /// plus the accumulated text being delivered for it.
  let streamingTurnId = $state<number | null>(null);
  let streamingContent = $state("");

  $effect(() => {
    // When the design loads/changes, refresh the sidebar and auto-open
    // the most recent conversation for this design.
    if (designPath) {
      refreshConversations();
    } else {
      conversations = [];
      activeConvId = null;
      turns = [];
    }
  });

  async function refreshConversations() {
    if (!designPath) return;
    loadingConvs = true;
    try {
      conversations = await invoke<ConversationSummary[]>("list_conversations", {
        designPath,
        limit: 50,
      });
      // Auto-select the most recent conversation if nothing is active.
      if (!activeConvId && conversations.length > 0) {
        await selectConversation(conversations[0].id);
      }
    } catch (e) {
      errorMsg = `list conversations failed: ${e}`;
    } finally {
      loadingConvs = false;
    }
  }

  async function selectConversation(id: number) {
    activeConvId = id;
    // Refresh the active summary so the header shows the right model
    // (the user might have created this conversation with a model
    // override that doesn't match the current `modelOverride` state).
    const conv = conversations.find((c) => c.id === id);
    activeConvSummary = conv ?? null;
    try {
      turns = await invoke<TurnRecord[]>("get_conversation_turns", { id });
      streamingTurnId = null;
      streamingContent = "";
      // Scroll the thread to the bottom so the latest turn is in view.
      requestAnimationFrame(() => {
        const el = document.getElementById("chat-thread");
        if (el) el.scrollTop = el.scrollHeight;
      });
    } catch (e) {
      errorMsg = `load conversation failed: ${e}`;
    }
  }

  async function newConversation() {
    if (!designPath || !design) return;
    const title = input.trim().slice(0, 60) || "New conversation";
    errorMsg = null;
    try {
      const id = await invoke<number>("create_conversation", {
        designPath,
        title,
        model: modelOverride || design.model,
      });
      const stub: ConversationSummary = {
        id,
        design_path: designPath,
        title,
        created_at: new Date().toISOString(),
        updated_at: new Date().toISOString(),
        model: modelOverride || design.model,
        turn_count: 0,
      };
      conversations = [stub, ...conversations];
      activeConvSummary = stub;
      await selectConversation(id);
    } catch (e) {
      errorMsg = `create conversation failed: ${e}`;
    }
  }

  async function deleteConversation(id: number, ev: Event) {
    ev.stopPropagation();
    if (!confirm("Delete this conversation? This cannot be undone.")) return;
    try {
      await invoke<boolean>("delete_conversation", { id });
      conversations = conversations.filter((c) => c.id !== id);
      if (activeConvId === id) {
        activeConvId = null;
        turns = [];
        if (conversations.length > 0) {
          await selectConversation(conversations[0].id);
        }
      }
    } catch (e) {
      errorMsg = `delete failed: ${e}`;
    }
  }

  async function send() {
    if (!designPath || !design || !activeConvId) {
      errorMsg = "Pick or create a conversation first.";
      return;
    }
    const userInput = input.trim();
    if (!userInput) return;

    errorMsg = null;
    sending = true;

    // Append the user turn optimistically so it shows up immediately.
    // The backend persists it for real; if it fails we drop the row.
    const optimisticId = Math.random() * 1e9; // local-only, never sent to backend
    turns = [
      ...turns,
      {
        id: optimisticId,
        conversation_id: activeConvId,
        role: "user",
        content: userInput,
        turn_index: turns.length,
        timestamp: new Date().toISOString(),
        trace_json: null,
      },
    ];
    // Reserve a slot for the assistant reply too — content starts empty,
    // populated as StepChunks arrive.
    streamingTurnId = Math.random() * 1e9 + 1;
    streamingContent = "";
    const placeholderAssistantId = streamingTurnId;
    turns = [
      ...turns,
      {
        id: placeholderAssistantId,
        conversation_id: activeConvId,
        role: "assistant",
        content: "",
        turn_index: turns.length,
        timestamp: new Date().toISOString(),
        trace_json: null,
      },
    ];

    input = "";
    requestAnimationFrame(() => {
      const el = document.getElementById("chat-thread");
      if (el) el.scrollTop = el.scrollHeight;
    });

    try {
      const mockResponses = useMock
        ? JSON.parse(mockResponsesJson || "{}")
        : {};

      const channel = new Channel<TraceEvent>();
      channel.onmessage = (evt: TraceEvent) => {
        switch (evt.type) {
          case "step_chunk": {
            if (streamingTurnId === placeholderAssistantId) {
              streamingContent += evt.delta;
            }
            break;
          }
          case "complete": {
            // Replace the placeholder assistant row with the final
            // text the backend returned, and stash the trace if any.
            const finalTrace = evt.trace;
            const finalResponse = extractFinalResponse(finalTrace);
            const finalTurn: TurnRecord = {
              id: placeholderAssistantId,
              conversation_id: activeConvId!,
              role: "assistant",
              content: finalResponse,
              turn_index: turns[turns.length - 1].turn_index,
              timestamp: new Date().toISOString(),
              trace_json: JSON.stringify(finalTrace),
            };
            turns = [...turns.slice(0, -1), finalTurn];
            streamingTurnId = null;
            streamingContent = "";

            // Bubble the trace up to App.svelte so the user can pop
            // over to the Trace view for this turn if they want.
            (finalTurn as any).__trace = finalTrace;
            onSwitchToTrace(finalTrace);
            break;
          }
          case "error": {
            errorMsg = `chat run failed: ${evt.message}`;
            break;
          }
        }
      };

      await invoke("send_message_stream", {
        args: {
          conversation_id: activeConvId,
          design_path: designPath,
          turn: userInput,
          provider: provider || null,
          base_url: baseUrl.trim() || null,
          api_key: apiKey.trim() || null,
          model: modelOverride,
          mock: useMock,
          mock_responses: mockResponses,
          max_steps: 8,
          timeout_ms: 120_000,
        },
        onEvent: channel,
      });

      // Refresh the sidebar so updated_at shifts this row to the top.
      await refreshConversations();
    } catch (e) {
      errorMsg = `send failed: ${e}`;
      // Drop the optimistic rows on failure.
      turns = turns.filter(
        (t) => t.id !== optimisticId && t.id !== placeholderAssistantId,
      );
    } finally {
      sending = false;
      streamingTurnId = null;
      streamingContent = "";
    }
  }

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

  function formatRelativeTime(iso: string): string {
    try {
      const d = new Date(iso);
      const diffMs = Date.now() - d.getTime();
      const sec = Math.floor(diffMs / 1000);
      if (sec < 60) return `${sec}s ago`;
      const min = Math.floor(sec / 60);
      if (min < 60) return `${min}m ago`;
      const hr = Math.floor(min / 60);
      if (hr < 24) return `${hr}h ago`;
      const day = Math.floor(hr / 24);
      if (day < 30) return `${day}d ago`;
      return d.toLocaleDateString();
    } catch {
      return iso;
    }
  }
</script>

<div class="chat-view">
  <!-- Left: conversations sidebar. -->
  <aside class="conv-rail">
    <div class="rail-header">
      <span class="eyebrow">Conversations</span>
      <button class="btn btn-primary btn-tiny" onclick={newConversation}>+ New</button>
    </div>
    {#if loadingConvs}
      <div class="rail-empty muted">Loading…</div>
    {:else if conversations.length === 0}
      <div class="rail-empty muted">
        No conversations yet for this design.<br />Click <strong>+ New</strong> to start one.
      </div>
    {:else}
      <ul class="conv-list">
        {#each conversations as c (c.id)}
          <li class="conv-row">
            <button
              class="conv-item"
              class:active={c.id === activeConvId}
              onclick={() => selectConversation(c.id)}
            >
              <div class="conv-title">{c.title}</div>
              <div class="conv-meta">
                <span class="mono small">{c.model || "—"}</span>
                <span>·</span>
                <span>{c.turn_count} turn{c.turn_count === 1 ? "" : "s"}</span>
                <span>·</span>
                <span>{formatRelativeTime(c.updated_at)}</span>
              </div>
            </button>
            <button class="conv-del" onclick={(e) => deleteConversation(c.id, e)} title="Delete conversation">
              ×
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  </aside>

  <!-- Center: chat thread -->
  <section class="thread">
    {#if !activeConvId}
      <div class="thread-empty">
        <p class="serif">No conversation selected.</p>
        <p class="muted">Open a design, then start a new conversation in the sidebar.</p>
      </div>
    {:else}
      <div class="thread-header">
        <span class="eyebrow">Chat · {design?.name ?? "?"}</span>
          <span class="thread-meta">
            {turns.length} turn{turns.length === 1 ? "" : "s"} ·
            <span class="mono">
              {(
                activeConvSummary?.model ||
                modelOverride ||
                design?.model ||
                ""
              )}
            </span>
          </span>
      </div>

      <div id="chat-thread" class="thread-messages">
        {#each turns as t (t.id)}
          {#if t.role === "user"}
            <div class="msg user">
              <div class="msg-role">you</div>
              <div class="msg-bubble user-bubble">{t.content}</div>
            </div>
          {:else}
            <div class="msg assistant">
              <div class="msg-role">assistant</div>
              <div class="msg-bubble assistant-bubble" class:streaming={streamingTurnId === t.id}>
                {#if streamingTurnId === t.id}{streamingContent || ""}{#if sending}<span class="cursor">▍</span>{/if}{:else}{t.content}{/if}
              </div>
              {#if t.trace_json}
                <div class="msg-actions">
                  <button
                    class="msg-action"
                    onclick={() => onSwitchToTrace(JSON.parse(t.trace_json!))}
                  >
                    🧠 View trace
                  </button>
                </div>
              {/if}
            </div>
          {/if}
        {/each}
      </div>

      <form
        class="composer"
        onsubmit={(e) => {
          e.preventDefault();
          send();
        }}
      >
        <textarea
          bind:value={input}
          placeholder="Ask the model…"
          disabled={sending}
          rows="2"
          onkeydown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              send();
            }
          }}
        ></textarea>
        <button class="btn btn-primary" type="submit" disabled={sending || !input.trim()}>
          {sending ? "…" : "Send"}
        </button>
      </form>
    {/if}

    {#if errorMsg}
      <div class="error">⚠ {errorMsg}</div>
    {/if}
  </section>
</div>

<style>
  .chat-view {
    display: flex;
    flex: 1;
    min-height: 0;
    gap: 0;
    overflow: hidden;
  }
  .conv-rail {
    flex: 0 0 240px;
    min-height: 0;
    border-right: 1px solid var(--line);
    background: #fbfaf5;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  .rail-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 14px 12px;
    border-bottom: 1px solid var(--line-soft);
  }
  .rail-empty {
    padding: 16px;
    font-size: 12px;
    line-height: 1.4;
    text-align: center;
  }
  .conv-list {
    list-style: none;
    padding: 6px 0;
    margin: 0;
    overflow-y: auto;
    flex: 1;
  }
  .conv-row {
    position: relative;
  }
  .conv-item {
    position: relative;
    width: 100%;
    text-align: left;
    background: transparent;
    border: 0;
    padding: 10px 14px 10px 14px;
    cursor: pointer;
    border-radius: 0;
    transition: background-color 0.15s ease;
    color: var(--text);
    padding-right: 26px;
  }
  .conv-item:hover {
    background: #f4f0e6;
  }
  .conv-item.active {
    background: var(--primary-soft);
    color: var(--primary);
  }
  .conv-title {
    font-size: 13px;
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    padding-right: 18px;
  }
  .conv-meta {
    font-size: 10.5px;
    color: var(--muted);
    display: flex;
    gap: 4px;
    margin-top: 3px;
  }
  .conv-del {
    position: absolute;
    right: 6px;
    top: 8px;
    width: 18px;
    height: 18px;
    border: 0;
    background: transparent;
    color: var(--muted);
    cursor: pointer;
    font-size: 14px;
    border-radius: 4px;
    line-height: 1;
    padding: 0;
    opacity: 0;
    transition: opacity 0.15s ease, background-color 0.15s ease, color 0.15s ease;
  }
  .conv-row:hover .conv-del,
  .conv-del:focus-visible {
    opacity: 1;
  }
  .conv-del:hover {
    background: var(--accent-danger-soft);
    color: var(--accent-danger);
  }

  .thread {
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  .thread-empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    height: 100%;
    color: var(--muted);
    text-align: center;
    padding: 40px;
  }
  .thread-empty .serif {
    font-size: 22px;
    margin-bottom: 8px;
    color: var(--text);
  }
  .thread-header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 14px 22px;
    border-bottom: 1px solid var(--line);
    background: white;
  }
  .thread-meta {
    font-size: 12px;
    color: var(--muted);
  }
  .thread-messages {
    flex: 1;
    overflow-y: auto;
    padding: 22px;
    display: flex;
    flex-direction: column;
    gap: 18px;
  }
  .msg {
    display: flex;
    flex-direction: column;
    max-width: 80%;
  }
  .msg.user {
    align-self: flex-end;
    align-items: flex-end;
  }
  .msg.assistant {
    align-self: flex-start;
    align-items: flex-start;
  }
  .msg-role {
    font-size: 10.5px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--muted);
    padding: 0 4px 4px;
  }
  .msg-bubble {
    padding: 10px 14px;
    border-radius: 14px;
    font-size: 13.5px;
    line-height: 1.5;
    white-space: pre-wrap;
    word-break: break-word;
  }
  .user-bubble {
    background: var(--primary);
    color: white;
    border-bottom-right-radius: 4px;
  }
  .assistant-bubble {
    background: white;
    border: 1px solid var(--line);
    color: var(--text);
    border-bottom-left-radius: 4px;
  }
  .assistant-bubble.streaming {
    background: var(--primary-soft);
    border-color: var(--primary-mid);
  }
  .cursor {
    display: inline-block;
    margin-left: 2px;
    color: var(--primary);
    animation: blink 1s steps(2) infinite;
  }
  @keyframes blink {
    0%, 50%  { opacity: 1; }
    51%, 100% { opacity: 0; }
  }
  .msg-actions {
    display: flex;
    gap: 6px;
    padding: 4px 6px;
  }
  .msg-action {
    background: transparent;
    border: 1px dashed var(--line);
    color: var(--muted);
    font-size: 11px;
    padding: 3px 8px;
    border-radius: 6px;
    cursor: pointer;
    font-family: inherit;
  }
  .msg-action:hover {
    color: var(--primary);
    border-color: var(--primary-mid);
  }
  .composer {
    padding: 12px 18px;
    border-top: 1px solid var(--line-soft);
    background: white;
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 10px;
    align-items: end;
  }
  textarea {
    border: 1px solid var(--line);
    border-radius: 10px;
    padding: 9px 12px;
    font-family: inherit;
    font-size: 13px;
    background: #fbfaf5;
    resize: vertical;
    min-height: 44px;
    max-height: 160px;
  }
  textarea:focus {
    outline: 2px solid var(--primary-soft);
    outline-offset: -1px;
    border-color: var(--primary-mid);
  }
  .btn-tiny {
    padding: 4px 10px;
    font-size: 11.5px;
  }
  .error {
    padding: 8px 14px;
    background: var(--accent-danger-soft);
    color: var(--accent-danger);
    font-size: 12px;
    border-top: 1px solid #f1d6d2;
  }
</style>
