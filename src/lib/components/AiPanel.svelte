<script lang="ts">
  import { app } from "#lib/state.svelte.js";
  import { errorText } from "#lib/api.js";
  import { prompts, streamAi, type AiStream } from "#lib/ai.js";
  import { confirmNoSecrets } from "#lib/secrets.js";
  import Icon from "./Icon.svelte";
  import { t } from "#lib/i18n/index.js";

  interface Entry {
    id: number;
    kind: "user" | "ai";
    label?: string;
    text: string;
    streaming?: boolean;
    error?: string;
    replyDraft?: boolean;
  }

  let entries = $state<Entry[]>([]);
  let input = $state("");
  let providerId = $state<string | null>(app.config?.defaultProvider ?? null);
  let current: AiStream | null = null;
  let busy = $state(false);
  let scroller = $state<HTMLElement>();
  let seq = 0;

  let m = $derived(app.message);
  let me = $derived.by(() => {
    const a = app.account(m?.account ?? app.activeAccount);
    return a?.name || a?.email || "";
  });

  // new conversation for every message
  let lastKey: string | null = null;
  $effect(() => {
    const key = app.selected;
    if (key !== lastKey) {
      lastKey = key;
      current?.cancel();
      entries = [];
    }
  });

  // at most one scroll per frame, without animations that interrupt each other
  let scrollPending = false;
  function scrollDown() {
    if (scrollPending) return;
    scrollPending = true;
    requestAnimationFrame(() => {
      scrollPending = false;
      if (scroller) scroller.scrollTop = scroller.scrollHeight;
    });
  }

  async function run(prompt: string, label: string, userText: string | null, replyDraft = false) {
    if (busy) return;
    if (userText) entries.push({ id: seq++, kind: "user", text: userText });
    entries.push({ id: seq++, kind: "ai", label, text: "", streaming: true, replyDraft });
    const entry = entries[entries.length - 1];
    busy = true;
    scrollDown();
    current = streamAi(prompt, providerId, (chunk) => {
      entry.text += chunk;
      scrollDown();
    });
    try {
      await current.done;
    } catch (e) {
      entry.error = errorText(e);
      if (/log ?in|login|authenticat|not logged|accedi|sign in|api key|unauthori[sz]ed|401/i.test(entry.error))
        entry.error += "\n\n" + t("The CLI is asking to sign in: open Settings → Intelligence and press “Test” on this provider to sign in inside the sandbox.");
    } finally {
      entry.text = entry.text.trim();
      entry.streaming = false;
      busy = false;
      current = null;
    }
  }

  function history() {
    const out: { q: string; a: string }[] = [];
    for (let i = 0; i < entries.length - 1; i++) {
      if (entries[i].kind === "user" && entries[i + 1].kind === "ai" && !entries[i + 1].error)
        out.push({ q: entries[i].text, a: entries[i + 1].text });
    }
    return out.slice(-6);
  }

  function send() {
    const q = input.trim();
    if (!q || busy) return;
    input = "";
    if (m) run(prompts.ask(m, q, history()), t("Answer"), q);
    else run(prompts.compose(q, me, "", null), t("Draft"), q, false);
  }

  function useAsReply(text: string) {
    if (!m) return;
    if (!confirmNoSecrets(text, t("the AI-generated draft"))) return;
    app.reply(m);
    if (app.draft) app.draft.body = text + app.draft.body;
  }

  function copy(text: string) {
    navigator.clipboard.writeText(text);
    app.notify(t("Copied to the clipboard"));
  }
</script>

<aside class="panel">
  <div class="top">
    <span class="title ai-gradient-text">{t("Assistant")}</span>
    <select class="provider" bind:value={providerId} title={t("AI provider")}>
      {#each app.config?.providers ?? [] as p (p.id)}
        <option value={p.id}>{p.name}</option>
      {/each}
    </select>
    <button class="tb-btn" aria-label={t("Close assistant")} onclick={() => (app.aiOpen = false)}>
      <Icon name="close" size={15} />
    </button>
  </div>

  <div class="scroll" bind:this={scroller}>
    {#if m}
      <div class="chips">
        <button class="chip" disabled={busy} onclick={() => run(prompts.summarize(m!), t("Summary"), null)}>
          <Icon name="sparkles" size={13} /> {t("Summarize")}
        </button>
        <button class="chip" disabled={busy} onclick={() => run(prompts.reply(m!, me, input), t("Draft reply"), input.trim() || null, true)}>
          <Icon name="reply" size={13} /> {t("Draft reply")}
        </button>
        <button class="chip" disabled={busy} onclick={() => run(prompts.ask(m!, t("What am I asked to do, and by when? List the actions."), []), t("Actions"), null)}>
          <Icon name="check" size={13} /> {t("What do I need to do?")}
        </button>
      </div>
    {:else}
      <p class="hint">{t("Select a message to summarize it or reply, or describe an email to write.")}</p>
    {/if}

    {#each entries as e (e.id)}
      {#if e.kind === "user"}
        <div class="bubble user">{e.text}</div>
      {:else}
        <div class="card" class:streaming={e.streaming}>
          <div class="card-head">
            <Icon name="sparkles" size={12} />
            <span>{e.label}</span>
            {#if e.streaming}<div class="spinner small"></div>{/if}
          </div>
          {#if e.text}<div class="text">{e.text}</div>{/if}
          {#if e.error}<div class="error">{e.error}</div>{/if}
          {#if !e.streaming && e.text}
            <div class="actions">
              {#if e.replyDraft && m}
                <button class="btn primary small" onclick={() => useAsReply(e.text)}>
                  <Icon name="reply" size={13} /> {t("Use as reply")}
                </button>
              {:else if !m}
                <button class="btn primary small" onclick={() => confirmNoSecrets(e.text, t("the AI-generated draft")) && app.compose({ body: e.text })}>
                  <Icon name="compose" size={13} /> {t("Open in the composer")}
                </button>
              {/if}
              <button class="btn small" onclick={() => copy(e.text)}><Icon name="copy" size={13} /> {t("Copy")}</button>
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
      rows="1"
      placeholder={m ? t("Ask something about this email…") : t("Describe the email to write…")}
      bind:value={input}
      onkeydown={(e) => {
        if (e.key === "Enter" && !e.shiftKey) {
          e.preventDefault();
          send();
        }
      }}
    ></textarea>
    {#if busy}
      <button type="button" class="send stop" aria-label={t("Stop")} onclick={() => current?.cancel()}>
        <Icon name="stop" size={12} fill />
      </button>
    {:else}
      <button type="submit" class="send" aria-label={t("Send")} disabled={!input.trim()}>
        <Icon name="arrowUp" size={15} stroke={2.2} />
      </button>
    {/if}
  </form>
</aside>

<style>
  .panel {
    width: 340px;
    flex-shrink: 0;
    height: 100%;
    display: flex;
    flex-direction: column;
    border-left: 0.5px solid var(--separator);
    background: var(--bg-sidebar);
  }
  .top {
    height: 52px;
    flex-shrink: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 8px 0 16px;
    border-bottom: 0.5px solid var(--separator);
  }
  .title {
    font-weight: 700;
    font-size: 14px;
    flex: 1;
  }
  .provider {
    height: 24px;
    max-width: 140px;
    border-radius: 6px;
    border: 0;
    background: var(--bg-input);
    padding: 0 6px;
    font-size: 12px;
    outline: none;
  }
  .scroll {
    flex: 1;
    overflow-y: auto;
    padding: 14px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .hint {
    color: var(--text-2);
    font-size: 12.5px;
    margin: 0;
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 26px;
    padding: 0 10px;
    border-radius: 13px;
    font-size: 12px;
    font-weight: 500;
    background: var(--bg-elevated);
    box-shadow: 0 0 0 0.5px var(--separator-strong), 0 1px 2px rgba(0, 0, 0, 0.05);
  }
  .chip :global(svg) {
    color: var(--ai-3);
  }
  .chip:hover:not(:disabled) {
    background: var(--bg-hover);
  }
  .chip:disabled {
    opacity: 0.5;
  }
  .bubble.user {
    align-self: flex-end;
    max-width: 85%;
    background: var(--accent);
    color: #fff;
    padding: 7px 12px;
    border-radius: 16px 16px 4px 16px;
    font-size: 13px;
    white-space: pre-wrap;
    user-select: text;
    -webkit-user-select: text;
  }
  .card {
    background: var(--bg-elevated);
    border-radius: 12px;
    padding: 10px 12px 12px;
    box-shadow: 0 0 0 0.5px var(--separator), 0 1px 3px rgba(0, 0, 0, 0.06);
    position: relative;
  }
  .card.streaming::before {
    content: "";
    position: absolute;
    inset: -1px;
    border-radius: 13px;
    padding: 1.5px;
    background: linear-gradient(110deg, var(--ai-1), var(--ai-2), var(--ai-3), var(--ai-4));
    /* opacity only: animated by the compositor, without repainting the border on every frame */
    animation: glow 1.2s ease-in-out infinite alternate;
    will-change: opacity;
    -webkit-mask: linear-gradient(#000 0 0) content-box, linear-gradient(#000 0 0);
    mask: linear-gradient(#000 0 0) content-box, linear-gradient(#000 0 0);
    -webkit-mask-composite: xor;
    mask-composite: exclude;
    pointer-events: none;
  }
  @keyframes glow {
    from {
      opacity: 0.35;
    }
    to {
      opacity: 1;
    }
  }
  .card-head {
    display: flex;
    align-items: center;
    gap: 5px;
    font-size: 11px;
    font-weight: 600;
    color: var(--text-2);
    text-transform: uppercase;
    letter-spacing: 0.03em;
    margin-bottom: 6px;
  }
  .card-head :global(svg) {
    color: var(--ai-3);
  }
  .spinner.small {
    width: 10px;
    height: 10px;
    border-width: 1.5px;
    margin-left: auto;
  }
  .text {
    white-space: pre-wrap;
    font-size: 13px;
    line-height: 1.5;
    user-select: text;
    -webkit-user-select: text;
    cursor: text;
  }
  .error {
    color: var(--danger);
    font-size: 12px;
    white-space: pre-wrap;
    font-family: ui-monospace, "JetBrains Mono", monospace;
    margin-top: 4px;
    user-select: text;
    -webkit-user-select: text;
  }
  .actions {
    display: flex;
    gap: 6px;
    margin-top: 10px;
  }
  .btn.small {
    height: 24px;
    padding: 0 9px;
    font-size: 12px;
  }
  .composer {
    display: flex;
    align-items: flex-end;
    gap: 6px;
    margin: 10px;
    padding: 6px 6px 6px 12px;
    border-radius: 18px;
    background: var(--bg-elevated);
    box-shadow: 0 0 0 0.5px var(--separator-strong);
  }
  textarea {
    flex: 1;
    border: 0;
    outline: none;
    resize: none;
    background: none;
    max-height: 120px;
    field-sizing: content;
    padding: 4px 0;
    line-height: 1.4;
  }
  .send {
    width: 26px;
    height: 26px;
    border-radius: 50%;
    flex-shrink: 0;
    display: grid;
    place-items: center;
    background: var(--accent);
    color: #fff;
  }
  .send:disabled {
    background: var(--separator-strong);
  }
  .send.stop {
    background: var(--text);
    color: var(--bg);
  }
</style>
