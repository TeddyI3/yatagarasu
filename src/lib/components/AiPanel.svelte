<script lang="ts">
  import { onMount } from "svelte";
  import { app } from "#lib/state.svelte.js";
  import { asksToSignIn } from "#lib/aistate.js";
  import { AiError, prompts, streamAi, wasCancelled, type AiStream } from "#lib/ai.js";
  import { confirmNoSecrets } from "#lib/secrets.js";
  import { press } from "#lib/keys.js";
  import Icon from "./Icon.svelte";
  import AiSetup from "./AiSetup.svelte";
  import { t } from "#lib/i18n/index.js";

  interface Entry {
    id: number;
    kind: "user" | "ai";
    label?: string;
    text: string;
    streaming?: boolean;
    error?: string;
    /** technical text of the error, closed */
    detail?: string | null;
    /** the program wants a sign-in: done in the settings, inside its isolation */
    signIn?: boolean;
    stopped?: boolean;
    replyDraft?: boolean;
    /** request sent, to try again */
    prompt?: string;
  }

  let entries = $state<Entry[]>([]);
  let input = $state("");
  /** provider chosen here; null = the default one, also when it changes in the settings */
  let chosen = $state<string | null>(null);
  let providers = $derived(app.config?.providers ?? []);
  let report = $derived(app.aiReport(chosen));
  onMount(() => {
    app.checkAi();
    // opened with the keyboard: ready to type
    if (!("pointer" in document.documentElement.dataset)) field?.focus();
  });
  const usable = (id: string) => ["available", "checking"].includes(app.aiStatus?.find((s) => s.id === id)?.state ?? "checking");
  let field = $state<HTMLTextAreaElement>();
  let current: AiStream | null = null;
  let busy = $state(false);
  let scroller = $state<HTMLElement>();
  let seq = 0;

  let m = $derived(app.multi ? null : app.current);
  /** a message is selected but its text is not here yet */
  let loading = $derived(app.loadingMessage && !!app.target && !m);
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
    entries.push({ id: seq++, kind: "ai", label, text: "", replyDraft, prompt });
    await stream(entries[entries.length - 1]);
  }

  /** Sends the request of an entry, the first time or again after an error. */
  async function stream(entry: Entry) {
    if (busy) return;
    Object.assign(entry, { text: "", error: undefined, detail: null, signIn: false, stopped: false, streaming: true });
    busy = true;
    scrollDown();
    const asking = report.provider;
    current = streamAi(entry.prompt!, asking?.id ?? null, (chunk) => {
      entry.text += chunk;
      scrollDown();
    });
    try {
      await current.done;
    } catch (e) {
      const { message, detail } = e as AiError;
      if (wasCancelled(e)) entry.stopped = true;
      else {
        entry.error = message;
        entry.detail = detail;
        entry.signIn = asking?.kind === "command" && asksToSignIn(`${message}\n${detail ?? ""}`);
        // a program that is gone, a key that is no longer good: the panel says so by itself
        app.checkAi();
      }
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
      if (entries[i].kind === "user" && entries[i + 1].kind === "ai" && entries[i + 1].text && !entries[i + 1].error)
        out.push({ q: entries[i].text, a: entries[i + 1].text });
    }
    return out.slice(-6);
  }

  /** what is typed below says how to reply */
  function draftReply() {
    const how = input.trim();
    input = "";
    run(prompts.reply(m!, me, how), t("Draft reply"), how || null, true);
  }

  function send() {
    const q = input.trim();
    if (!q || busy || loading) return;
    input = "";
    if (m) run(prompts.ask(m, q, history()), t("Answer"), q);
    else run(prompts.compose(q, me, "", null), t("Draft"), q, false);
  }

  async function useAsReply(text: string) {
    const to = m;
    if (!to || !(await confirmNoSecrets(text, t("the AI-generated draft")))) return;
    app.reply(to);
    if (app.draft) app.draft.body = text + app.draft.body;
  }
  async function openDraft(text: string) {
    if (await confirmNoSecrets(text, t("the AI-generated draft"))) app.compose({ body: text });
  }

  function copy(text: string) {
    navigator.clipboard.writeText(text);
    app.notify(t("Copied to the clipboard"));
  }
</script>

<aside class="panel" aria-label={t("Assistant")}>
  <div class="top">
    <span class="title ai-gradient-text">{t("Assistant")}</span>
    {#if providers.length > 1}
      <select class="provider" value={report.provider?.id} onchange={(e) => (chosen = e.currentTarget.value)} title={t("AI provider")} aria-label={t("AI provider")}>
        {#each providers as p (p.id)}
          <option value={p.id}>{usable(p.id) ? p.name : t("{0} (not available)", p.name)}</option>
        {/each}
      </select>
    {:else if report.provider}
      <span class="only" title={t("AI provider")}>{report.provider.name}</span>
    {/if}
    <button class="tb-btn" aria-label={t("Close assistant")} onclick={() => (app.aiOpen = false)}>
      <Icon name="close" size={15} />
    </button>
  </div>

  {#if report.state !== "available"}
    <div class="scroll"><AiSetup {report} /></div>
  {:else}
  <div class="scroll" bind:this={scroller} role="log" aria-label={t("Conversation with the assistant")}>
    {#if m || loading}
      <div class="chips">
        <button class="chip" disabled={busy || !m} onclick={() => run(prompts.summarize(m!), t("Summary"), null)}>
          <Icon name="sparkles" size={13} /> {t("Summarize")}
        </button>
        <button class="chip" disabled={busy || !m} onclick={draftReply}>
          <Icon name="reply" size={13} /> {t("Draft reply")}
        </button>
        <button class="chip" disabled={busy || !m} onclick={() => run(prompts.ask(m!, t("What am I asked to do, and by when? List the actions."), []), t("Actions"), null)}>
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
        <div class="card" class:streaming={e.streaming} aria-busy={e.streaming}>
          <div class="card-head">
            <Icon name="sparkles" size={12} />
            <span>{e.label}</span>
            {#if e.streaming}<div class="spinner small"></div>{/if}
          </div>
          {#if e.text}<div class="text">{e.text}</div>{/if}
          {#if e.error}
            <div class="error">{e.error}</div>
            {#if e.signIn}<p class="hint">{t("The program wants you to sign in. In the settings press “Test” on this provider: the sign-in happens there, inside its isolation.")}</p>{/if}
            {#if e.detail}<details class="hint"><summary>{t("Technical details")}</summary><pre>{e.detail}</pre></details>{/if}
          {:else if e.stopped}
            <p class="hint">{t("Stopped")}</p>
          {/if}
          {#if !e.streaming && (e.error || e.stopped)}
            <div class="actions">
              <button class="btn small" disabled={busy} onclick={() => stream(e)}><Icon name="refresh" size={13} /> {t("Try again")}</button>
              {#if e.error}<button class="btn small" onclick={() => app.openAiSettings()}>{t("AI settings")}</button>{/if}
            </div>
          {:else if !e.streaming && e.text}
            <div class="actions">
              {#if e.replyDraft && m}
                <button class="btn primary small" onclick={() => useAsReply(e.text)}>
                  <Icon name="reply" size={13} /> {t("Use as reply")}
                </button>
              {:else if !m}
                <button class="btn primary small" onclick={() => openDraft(e.text)}>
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
      bind:this={field}
      rows="1"
      placeholder={m || loading ? t("Ask something about this email…") : t("Describe the email to write…")}
      aria-label={m || loading ? t("Ask something about this email…") : t("Describe the email to write…")}
      bind:value={input}
      onkeydown={(e) => {
        // back to the list and its keys
        if (e.key === "Escape" && press(e)) e.currentTarget.blur();
        if (e.key === "Enter" && !e.shiftKey && press(e)) {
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
      <button type="submit" class="send" aria-label={t("Send")} disabled={!input.trim() || loading}>
        <Icon name="arrowUp" size={15} stroke={2.2} />
      </button>
    {/if}
  </form>
  {/if}
</aside>

<style>
  .panel {
    width: 340px;
    flex-shrink: 0;
    height: 100%;
    display: flex;
    flex-direction: column;
    border-radius: 12px;
    background: var(--island);
    overflow: hidden;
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
    max-width: 210px;
    border-radius: 6px;
    border: 0;
    background: var(--bg-input);
    padding: 0 6px;
    font-size: 12px;
  }
  .only {
    max-width: 140px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
    color: var(--text-2);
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
  .hint summary {
    cursor: default;
  }
  .hint pre {
    margin: 4px 0 0;
    font: 12px/1.45 var(--font-mono);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    max-height: 160px;
    overflow: auto;
    user-select: text;
    -webkit-user-select: text;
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
    box-shadow: inset 0 0 0 1px var(--separator-strong);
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
    color: var(--accent-fg);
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
    box-shadow: var(--shadow-card);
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
    font-size: 12px;
    font-weight: 600;
    color: var(--text-2);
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
    box-shadow: 0 0 0 1px var(--field-edge);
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
    color: var(--accent-fg);
  }
  .send:disabled {
    background: var(--separator-strong);
    color: var(--text-2);
  }
  .send.stop {
    background: var(--text);
    color: var(--bg);
  }
</style>
