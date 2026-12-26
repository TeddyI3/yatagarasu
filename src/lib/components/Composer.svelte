<script lang="ts">
  import { app } from "#lib/state.svelte.js";
  import { onDestroy, onMount, tick } from "svelte";
  import { api, errorText, type Outgoing } from "#lib/api.js";
  import { fileSize } from "#lib/format.js";
  import { prompts, rewriteModes, splitSubject, streamAi, wasCancelled, type AiStream } from "#lib/ai.js";
  import { confirmNoSecrets, findSecrets } from "#lib/secrets.js";
  import { press } from "#lib/keys.js";
  import { inFront, modal } from "#lib/dialog.js";
  import Icon from "./Icon.svelte";
  import AiSetup from "./AiSetup.svelte";
  import ContextMenu from "./ContextMenu.svelte";
  import { t } from "#lib/i18n/index.js";

  let d = $derived(app.draft!);
  let showCc = $state(!!app.draft?.cc || !!app.draft?.bcc);
  let sending = $state(false);
  let aiPrompt = $state("");
  /** "setup": there is no AI to ask, and why */
  let aiMode = $state<"idle" | "prompt" | "running" | "setup">("idle");
  /** where the "Rewrite" menu is open */
  let rewriteMenu = $state<{ x: number; y: number } | null>(null);
  let sheet = $state<HTMLElement>();
  let backup: string | null = $state(null);
  let current: AiStream | null = null;
  let bodyEl = $state<HTMLTextAreaElement>();
  let promptEl = $state<HTMLInputElement>();
  let toEl = $state<HTMLInputElement>();
  let ccEl = $state<HTMLInputElement>();

  let acc = $derived(app.account(d.account));
  let me = $derived(acc?.name || acc?.email || "");
  let senders = $derived(app.accounts.filter((a) => a.hasSecret));
  let totalSize = $derived(d.attachments.reduce((n, a) => n + a.size, 0));
  let closing = $state(false);
  let savingDraft = $state(false);

  // saved state: tells whether there are changes to put in the draft.
  // Compared field by field: before, the whole body was serialized to JSON on
  // every keystroke and every piece of AI-generated text.
  type Snap = { account: string; to: string; cc: string; bcc: string; subject: string; body: string; tokens: string };
  const snapshot = (): Snap => ({
    account: d.account,
    to: d.to,
    cc: d.cc,
    bcc: d.bcc,
    subject: d.subject,
    body: d.body,
    tokens: d.attachments.map((a) => a.token).join(","),
  });
  const same = (a: Snap, b: Snap) =>
    a.body === b.body &&
    a.subject === b.subject &&
    a.to === b.to &&
    a.cc === b.cc &&
    a.bcc === b.bcc &&
    a.account === b.account &&
    a.tokens === b.tokens;
  // one that was taken back is not saved anywhere: closing asks
  let saved = $state.raw<Snap>(app.draft?.unsaved ? { ...snapshot(), account: "" } : snapshot());
  let dirty = $derived(!same(snapshot(), saved));

  function outgoing(): Outgoing {
    return {
      account: d.account,
      to: splitList(d.to),
      cc: splitList(d.cc),
      bcc: splitList(d.bcc),
      subject: d.subject,
      body: d.body,
      inReplyTo: d.inReplyTo,
      references: d.references,
      attachments: d.attachments.map((a) => a.token),
      draftUid: d.draftUid,
      draftFolder: d.draftFolder,
    };
  }

  /** the draft being saved, if any: sending waits for it, or that copy would stay in Drafts */
  let saving = Promise.resolve();
  function saveDraft(silent = false) {
    if (!savingDraft && !sending) saving = storeDraft(silent);
    return saving;
  }
  async function storeDraft(silent: boolean) {
    savingDraft = true;
    const state = snapshot();
    try {
      const r = await api.saveDraft(outgoing());
      d.draftFolder = r.folder;
      d.draftUid = r.uid;
      saved = state;
      if (!silent) app.notify(t("Draft saved"));
      if (app.view.kind === "folder" && app.view.path === r.folder && app.view.account === d.account) app.loadMessages(true);
    } catch (e) {
      if (!silent) app.notify(errorText(e), "error");
    } finally {
      savingDraft = false;
    }
  }

  // autosave every 45 seconds if there are changes
  const autosave = setInterval(() => {
    if (dirty && aiMode === "idle" && (d.body.trim() || d.subject.trim())) saveDraft(true);
  }, 45_000);
  onDestroy(() => clearInterval(autosave));

  async function addFiles() {
    try {
      d.attachments.push(...(await api.pickAttachments()));
    } catch (e) {
      app.notify(errorText(e), "error");
    }
  }

  function removeFile(token: string) {
    d.attachments = d.attachments.filter((a) => a.token !== token);
    api.removeAttachment(token).catch(() => {});
  }

  // Reply: cursor at the top of the body; new message: on the recipient. Only
  // when the window opens: as an effect on `to` it ran again at the first letter
  // typed there, and the rest of the address ended up in the body.
  onMount(() => {
    if (d.to) {
      bodyEl?.focus();
      bodyEl?.setSelectionRange(0, 0);
    } else toEl?.focus();
  });

  const QUOTE_RE = /\n*(?:Il giorno .+ ha scritto:|On .+ wrote:|---------- (?:Messaggio inoltrato|Forwarded message) ----------)[\s\S]*$/;
  function splitQuote(body: string) {
    const m = body.match(QUOTE_RE);
    return m ? { mine: body.slice(0, m.index).trim(), quoted: body.slice(m.index) } : { mine: body.trim(), quoted: "" };
  }

  const splitList = (s: string) =>
    s
      .split(/[,;]/)
      .map((x) => x.trim())
      .filter(Boolean);

  async function send() {
    // Ctrl+Enter again while it is leaving: the message would go out twice
    if (sending) return;
    if (!d.to.trim() && !d.cc.trim() && !d.bcc.trim()) {
      toEl?.focus();
      return app.notify(t("Add at least one recipient"), "error");
    }
    if (totalSize > 25 * 1024 * 1024) return app.notify(t("Attachments exceed 25 MB"), "error");
    if (!(await confirmNoSecrets(`${d.subject}\n${d.body}`, t("the message")))) return;
    sending = true;
    try {
      await saving;
      const draft = d;
      if (app.prefs.undoSend === "0") {
        await api.sendMessage(outgoing());
        app.draft = null;
        app.sent(draft);
      } else {
        await app.sendLater(draft, outgoing());
        app.draft = null;
      }
    } catch (e) {
      app.notify(errorText(e), "error");
    } finally {
      sending = false;
    }
  }

  let saveButton = $state<HTMLButtonElement>();
  let writingIn: HTMLElement | null = null;
  function close() {
    if (sending) return app.notify(t("The message is being sent…"));
    const written = [d.to, d.cc, d.bcc, d.subject, splitQuote(d.body).mine].some((x) => x.trim()) || d.attachments.length;
    if (!dirty || !written) return discard(false);
    writingIn = document.activeElement as HTMLElement | null;
    closing = true;
    tick().then(() => saveButton?.focus());
  }
  function keepWriting() {
    closing = false;
    writingIn?.focus();
  }

  /** Closes the composer; `deleteServer` also deletes the draft saved on the server. */
  async function discard(deleteServer: boolean) {
    current?.cancel();
    const { account, draftUid, draftFolder, attachments } = d;
    app.draft = null;
    attachments.forEach((a) => api.removeAttachment(a.token).catch(() => {}));
    if (deleteServer && draftUid !== null && draftFolder) {
      await api.deleteMessage(account, draftFolder, draftUid).catch(() => {});
      if (app.viewRole === "drafts") app.loadMessages(true);
    }
  }

  async function saveAndClose() {
    await saveDraft();
    if (!dirty) discard(false);
  }

  async function runAi(prompt: string, apply: (full: string) => void, quoted: string) {
    backup = d.body;
    aiMode = "running";
    let out = "";
    d.body = quoted;
    // the body (with any quote) is updated at most once per frame
    let frame = 0;
    current = streamAi(prompt, null, (t) => {
      out += t;
      if (!frame)
        frame = requestAnimationFrame(() => {
          frame = 0;
          d.body = out + quoted;
        });
    });
    try {
      await current.done;
      cancelAnimationFrame(frame);
      frame = 0;
      apply(out.trim());
      const leaked = findSecrets(out);
      if (leaked.length) app.notify(t("Warning: the generated text contains {0}. Check it before sending.", leaked.join(", ")), "error");
    } catch (e) {
      cancelAnimationFrame(frame);
      frame = 0;
      if (backup !== null) d.body = backup;
      if (!wasCancelled(e)) app.notify(errorText(e), "error");
    } finally {
      aiMode = "idle";
      current = null;
    }
  }

  /** Runs an AI action, or says what is missing for it. */
  async function withAi(go: () => void) {
    if (await app.aiUsable()) go();
    else aiMode = "setup";
  }
  // set up in the meantime (the settings open over this window)
  $effect(() => {
    if (aiMode === "setup" && app.aiReport().state === "available") aiMode = "idle";
  });

  function writeWithAi() {
    const instruction = aiPrompt.trim();
    if (!instruction) return;
    aiPrompt = "";
    const { quoted } = splitQuote(d.body);
    const isReply = !!d.context && !!d.inReplyTo;
    const prompt = isReply
      ? prompts.reply(d.context!, me, instruction)
      : prompts.compose(instruction, me, d.to, d.context);
    runAi(
      prompt,
      (full) => {
        if (isReply) {
          d.body = full + "\n" + quoted;
        } else {
          const { subject, body } = splitSubject(full);
          if (subject && !d.subject) d.subject = subject;
          d.body = body + (quoted ? "\n" + quoted : "");
        }
      },
      quoted,
    );
  }

  function rewrite(how: string) {
    const { mine, quoted } = splitQuote(d.body);
    if (!mine) return app.notify(t("Write something to rewrite first"), "error");
    runAi(prompts.rewrite(mine, how), (full) => (d.body = full + (quoted ? "\n" + quoted : "")), quoted ? "\n" + quoted : "");
  }

  function onKey(e: KeyboardEvent) {
    // the settings can be open over this window
    if (e.defaultPrevented || !inFront(sheet)) return;
    const how = press(e);
    if (!how) return;
    if (how === "command" && e.key === "Enter") {
      e.preventDefault();
      send();
    } else if (how === "command" && e.key.toLowerCase() === "s") {
      e.preventDefault();
      saveDraft();
    } else if (e.key === "Escape") {
      e.preventDefault();
      if (closing) keepWriting();
      else if (aiMode === "running") current?.cancel();
      else if (aiMode !== "idle") aiMode = "idle";
      else close();
    }
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="backdrop">
  <div class="sheet" bind:this={sheet} use:modal role="dialog" aria-modal="true" aria-label={t("New message")}>
    <header>
      <span class="title">{d.subject || t("New message")}</span>
      <span class="state">{savingDraft ? t("Saving…") : d.draftUid !== null && !dirty ? t("Draft saved") : ""}</span>
      <button class="tb-btn" title={t("Attach files (or drop them on the window)")} aria-label={t("Attach")} onclick={addFiles}><Icon name="paperclip" size={16} /></button>
      <button class="tb-btn" title={t("Save draft (Ctrl+S)")} aria-label={t("Save draft")} disabled={savingDraft} onclick={() => saveDraft()}><Icon name="drafts" size={16} /></button>
      <button class="send" title={t("Send (Ctrl+Enter)")} disabled={sending} onclick={send}>
        {#if sending}<div class="spinner white"></div>{:else}<Icon name="sent" size={14} stroke={1.9} />{/if}
        <span>{t("Send")}</span>
        <kbd>Ctrl ↵</kbd>
      </button>
      <button class="tb-btn" aria-label={t("Close")} onclick={close}><Icon name="close" size={16} /></button>
    </header>

    {#if closing}
      <div class="closing" role="alert">
        <span>{t("Do you want to save this message as a draft?")}</span>
        <button class="btn small" onclick={keepWriting}>{t("Cancel")}</button>
        <button class="btn small danger" onclick={() => discard(true)}>{t("Delete")}</button>
        <button class="btn small primary" bind:this={saveButton} onclick={saveAndClose}>{t("Save draft")}</button>
      </div>
    {/if}

    <div class="fields">
      {#if senders.length > 1}
        <label class="frow">
          <span>{t("From:")}</span>
          <select class="from" bind:value={d.account}>
            {#each senders as a (a.id)}
              <option value={a.id}>{a.name ? `${a.name} <${a.email}>` : a.email}</option>
            {/each}
          </select>
        </label>
      {/if}
      <label class="frow">
        <span>{t("To:")}</span>
        <input bind:this={toEl} bind:value={d.to} />
        {#if !showCc}<button class="cc-toggle" onclick={() => ((showCc = true), tick().then(() => ccEl?.focus()))}>{t("Cc/Bcc")}</button>{/if}
      </label>
      {#if showCc}
        <label class="frow"><span>Cc:</span><input bind:this={ccEl} bind:value={d.cc} /></label>
        <label class="frow"><span>{t("Bcc:")}</span><input bind:value={d.bcc} /></label>
      {/if}
      <label class="frow"><span>{t("Subject:")}</span><input bind:value={d.subject} /></label>
    </div>

    <div class="ai-bar">
      {#if aiMode === "prompt"}
        <form
          class="ai-input"
          onsubmit={(e) => {
            e.preventDefault();
            writeWithAi();
          }}
        >
          <Icon name="sparkles" size={14} />
          <input bind:this={promptEl} bind:value={aiPrompt} aria-label={t("Instructions for the AI")} placeholder={d.inReplyTo ? t("How do you want to reply? E.g. “accept and suggest Thursday”") : t("Describe the email to write…")} />
          <button type="submit" class="btn primary small" disabled={!aiPrompt.trim()}>{t("Write")}</button>
        </form>
      {:else if aiMode === "running"}
        <div class="ai-running">
          <span>{t("The assistant is writing…")}</span>
          <button class="btn small" onclick={() => current?.cancel()}>{t("Stop")}</button>
        </div>
      {:else if aiMode === "setup"}
        <AiSetup report={app.aiReport()} compact />
        <button class="tb-btn" aria-label={t("Close")} onclick={() => (aiMode = "idle")}><Icon name="close" size={13} /></button>
      {:else}
        <button
          class="ai-chip"
          onclick={() =>
            withAi(() => {
              aiMode = "prompt";
              requestAnimationFrame(() => promptEl?.focus());
            })}
        >
          <Icon name="sparkles" size={13} /> {t("Write with AI")}
        </button>
        <button
          class="ai-chip"
          aria-haspopup="menu"
          aria-expanded={!!rewriteMenu}
          onclick={(e) => {
            const r = e.currentTarget.getBoundingClientRect();
            withAi(() => (rewriteMenu = { x: r.left, y: r.bottom + 4 }));
          }}
        >
          {t("Rewrite")} <Icon name="chevronDown" size={12} />
        </button>
        {#if backup !== null}
          <button
            class="ai-chip plain"
            onclick={() => {
              d.body = backup!;
              backup = null;
            }}>{t("Undo AI")}</button
          >
        {/if}
      {/if}
    </div>

    <textarea bind:this={bodyEl} class="body" bind:value={d.body} readonly={aiMode === "running"} aria-label={t("Message text")} spellcheck="true"></textarea>

    {#if d.attachments.length}
      <div class="files">
        {#each d.attachments as a (a.token)}
          <span class="file" title={a.mime}>
            <Icon name="paperclip" size={13} />
            <span class="fname">{a.name}</span>
            <span class="fsize">{fileSize(a.size)}</span>
            <button class="fx" aria-label={t("Remove {0}", a.name)} onclick={() => removeFile(a.token)}><Icon name="close" size={11} /></button>
          </span>
        {/each}
        <span class="ftotal" class:over={totalSize > 25 * 1024 * 1024}>{fileSize(totalSize)} / 25 MB</span>
      </div>
    {/if}
  </div>
</div>

{#if rewriteMenu}
  <ContextMenu x={rewriteMenu.x} y={rewriteMenu.y} items={rewriteModes.map((r) => ({ label: r.label, action: () => rewrite(r.how) }))} onclose={() => (rewriteMenu = null)} />
{/if}

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: var(--scrim);
    display: grid;
    place-items: center;
    z-index: 50;
  }
  .sheet {
    width: min(760px, calc(100vw - 80px));
    height: min(620px, calc(100vh - 80px));
    background: var(--bg-elevated);
    border-radius: 12px;
    box-shadow: var(--shadow-sheet);
    display: flex;
    flex-direction: column;
    overflow: hidden;
    animation: var(--enter-sheet);
  }
  header {
    height: 46px;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 8px 0 12px;
    border-bottom: 0.5px solid var(--separator);
  }
  /* the one primary of the composer: inverted, with its shortcut */
  .send {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    height: 30px;
    padding: 0 8px 0 12px;
    border-radius: 8px;
    background: var(--primary);
    color: var(--on-primary);
    font-weight: 500;
  }
  .send:hover:not(:disabled) {
    filter: brightness(1.08);
  }
  .send kbd {
    border: 0;
    color: inherit;
    opacity: 0.6;
  }
  .send:active:not(:disabled) {
    background: color-mix(in oklch, var(--primary) 82%, var(--bg));
    filter: none;
  }
  .send:disabled {
    opacity: 0.6;
  }
  /* on the inverted primary: follows its text colour in both themes */
  .spinner.white {
    border-color: color-mix(in oklch, currentColor 35%, transparent);
    border-top-color: currentColor;
  }
  .title {
    flex: 1;
    font-weight: 600;
    text-align: center;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .fields {
    padding: 0 18px;
  }
  .frow {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 36px;
    border-bottom: 0.5px solid var(--separator);
  }
  .frow span {
    color: var(--text-2);
    min-width: 54px;
  }
  .frow input {
    flex: 1;
    border: 0;
    outline: none;
    background: none;
    height: 100%;
  }
  .cc-toggle {
    color: var(--text-2);
    font-size: 12px;
  }
  .cc-toggle:hover {
    color: var(--accent-text);
  }
  .ai-bar {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 8px 14px;
    min-height: 44px;
  }
  .ai-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 26px;
    padding: 0 10px;
    border-radius: 8px;
    font-size: 12px;
    font-weight: 500;
    background: var(--bg-input);
    box-shadow: inset 0 0 0 1px var(--separator-strong);
  }
  .ai-chip:hover:not(:disabled) {
    background: color-mix(in srgb, var(--text) 7%, var(--bg-input));
  }
  .ai-chip:active:not(:disabled) {
    background: color-mix(in srgb, var(--text) 14%, var(--bg-input));
  }
  .ai-chip :global(svg:first-child) {
    color: var(--accent-text);
  }
  .ai-chip.plain {
    color: var(--text-2);
  }
  .ai-input {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 32px;
    padding: 0 4px 0 10px;
    border-radius: 9px;
    background: var(--bg-input);
    box-shadow: 0 0 0 1.5px var(--accent-text);
  }
  .ai-input :global(svg) {
    color: var(--accent-text);
  }
  .ai-input input {
    flex: 1;
    border: 0;
    outline: none;
    background: none;
  }
  .ai-running {
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-weight: 600;
  }
  .btn.small {
    height: 24px;
    padding: 0 10px;
    font-size: 12px;
  }
  .state {
    font-size: 12px;
    color: var(--text-2);
    white-space: nowrap;
  }
  .closing {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 14px;
    background: color-mix(in srgb, var(--accent) 10%, transparent);
    border-bottom: 0.5px solid var(--separator);
    font-size: 12px;
  }
  .closing span {
    flex: 1;
    font-weight: 500;
  }
  .from {
    flex: 1;
    appearance: none;
    -webkit-appearance: none;
    cursor: pointer;
    border: 0;
    background: none;
    height: 100%;
    font: inherit;
    color: inherit;
  }
  .files {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    align-items: center;
    padding: 8px 16px 12px;
    border-top: 0.5px solid var(--separator);
  }
  .file {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 26px;
    padding: 0 4px 0 9px;
    border-radius: 7px;
    background: var(--bg-input);
    font-size: 12px;
    max-width: 260px;
  }
  .fname {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .fsize,
  .ftotal {
    color: var(--text-2);
    font-size: 12px;
    white-space: nowrap;
  }
  .ftotal.over {
    color: var(--danger);
    font-weight: 600;
  }
  .fx {
    width: 18px;
    height: 18px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    color: var(--text-2);
  }
  .fx:hover {
    background: var(--bg-selected-muted);
  }
  .body {
    flex: 1;
    border: 0;
    outline: none;
    resize: none;
    padding: 6px 20px 20px;
    background: none;
    font-size: 14px;
    line-height: 1.55;
  }
</style>
