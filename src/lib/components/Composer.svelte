<script lang="ts">
  import { app } from "#lib/state.svelte.js";
  import { onDestroy } from "svelte";
  import { api, errorText, type Outgoing } from "#lib/api.js";
  import { fileSize } from "#lib/format.js";
  import { prompts, rewriteModes, splitSubject, streamAi, type AiStream } from "#lib/ai.js";
  import { confirmNoSecrets, findSecrets } from "#lib/secrets.js";
  import Icon from "./Icon.svelte";
  import { t } from "#lib/i18n/index.js";

  let d = $derived(app.draft!);
  let showCc = $state(!!app.draft?.cc || !!app.draft?.bcc);
  let sending = $state(false);
  let aiPrompt = $state("");
  let aiMode = $state<"idle" | "prompt" | "running">("idle");
  let showRewrite = $state(false);
  let backup: string | null = $state(null);
  let current: AiStream | null = null;
  let bodyEl = $state<HTMLTextAreaElement>();
  let promptEl = $state<HTMLInputElement>();
  let toEl = $state<HTMLInputElement>();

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
  let saved = $state.raw(snapshot());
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

  async function saveDraft(silent = false) {
    if (savingDraft || sending) return;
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

  $effect(() => {
    // reply: cursor at the top of the body; new message: on the recipient
    if (app.draft?.to) {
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
    if (!d.to.trim() && !d.cc.trim() && !d.bcc.trim()) return app.notify(t("Add at least one recipient"), "error");
    if (!confirmNoSecrets(`${d.subject}\n${d.body}`, t("the message"))) return;
    if (totalSize > 25 * 1024 * 1024) return app.notify(t("Attachments exceed 25 MB"), "error");
    sending = true;
    try {
      await api.sendMessage(outgoing());
      const ctx = d.context;
      if (ctx && !ctx.draft && d.inReplyTo) api.setFlag(ctx.account, ctx.folder, ctx.uid, "answered", true).catch(() => {});
      const wasDraft = d.draftUid !== null;
      app.draft = null;
      app.notify(t("Message sent"));
      if (wasDraft && app.viewRole === "drafts") app.loadMessages(true);
    } catch (e) {
      app.notify(errorText(e), "error");
    } finally {
      sending = false;
    }
  }

  function close() {
    if (dirty && (splitQuote(d.body).mine || d.subject || d.attachments.length)) {
      closing = true;
      return;
    }
    discard(false);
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
    showRewrite = false;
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
      if (e !== t("Cancelled")) app.notify(errorText(e), "error");
    } finally {
      aiMode = "idle";
      current = null;
    }
  }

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
    if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
      e.preventDefault();
      send();
    } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
      e.preventDefault();
      saveDraft();
    } else if (e.key === "Escape") {
      e.preventDefault();
      if (closing) closing = false;
      else if (aiMode === "running") current?.cancel();
      else if (aiMode === "prompt" || showRewrite) {
        aiMode = "idle";
        showRewrite = false;
      } else close();
    }
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="backdrop">
  <div class="sheet" role="dialog" aria-label={t("New message")}>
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
      <div class="closing">
        <span>{t("Do you want to save this message as a draft?")}</span>
        <button class="btn small" onclick={() => (closing = false)}>{t("Cancel")}</button>
        <button class="btn small danger" onclick={() => discard(true)}>{t("Delete")}</button>
        <button class="btn small primary" onclick={saveAndClose}>{t("Save draft")}</button>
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
        {#if !showCc}<button class="cc-toggle" onclick={() => (showCc = true)}>{t("Cc/Bcc")}</button>{/if}
      </label>
      {#if showCc}
        <label class="frow"><span>Cc:</span><input bind:value={d.cc} /></label>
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
          <input bind:this={promptEl} bind:value={aiPrompt} placeholder={d.inReplyTo ? t("How do you want to reply? E.g. “accept and suggest Thursday”") : t("Describe the email to write…")} />
          <button type="submit" class="btn primary small" disabled={!aiPrompt.trim()}>{t("Write")}</button>
        </form>
      {:else if aiMode === "running"}
        <div class="ai-running">
          <span class="ai-gradient-text">{t("The assistant is writing…")}</span>
          <button class="btn small" onclick={() => current?.cancel()}>{t("Stop")}</button>
        </div>
      {:else}
        <button
          class="ai-chip"
          onclick={() => {
            aiMode = "prompt";
            requestAnimationFrame(() => promptEl?.focus());
          }}
        >
          <Icon name="sparkles" size={13} /> {t("Write with AI")}
        </button>
        <div class="rw">
          <button class="ai-chip" onclick={() => (showRewrite = !showRewrite)}>
            {t("Rewrite")} <Icon name="chevronDown" size={12} />
          </button>
          {#if showRewrite}
            <div class="menu">
              {#each rewriteModes as r}
                <button onclick={() => rewrite(r.how)}>{r.label}</button>
              {/each}
            </div>
          {/if}
        </div>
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

    <textarea bind:this={bodyEl} class="body" bind:value={d.body} readonly={aiMode === "running"} spellcheck="true"></textarea>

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

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.18);
    display: grid;
    place-items: center;
    z-index: 50;
    animation: fade 0.15s ease-out;
  }
  @keyframes fade {
    from {
      opacity: 0;
    }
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
    animation: pop 0.22s cubic-bezier(0.2, 0.9, 0.3, 1.15);
  }
  @keyframes pop {
    from {
      transform: translateY(12px) scale(0.97);
      opacity: 0;
    }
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
    color: var(--text-3);
    font-size: 12px;
  }
  .cc-toggle:hover {
    color: var(--accent);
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
    border-radius: 13px;
    font-size: 12px;
    font-weight: 500;
    background: var(--bg-input);
  }
  .ai-chip:hover {
    background: var(--bg-selected-muted);
  }
  .ai-chip :global(svg:first-child) {
    color: var(--ai-3);
  }
  .ai-chip.plain {
    color: var(--text-2);
  }
  .rw {
    position: relative;
  }
  .menu {
    position: absolute;
    top: 30px;
    left: 0;
    z-index: 5;
    min-width: 160px;
    padding: 5px;
    border-radius: 9px;
    background: var(--bg-elevated);
    box-shadow: var(--shadow-sheet);
    display: flex;
    flex-direction: column;
  }
  .menu button {
    text-align: left;
    padding: 5px 10px;
    border-radius: 5px;
  }
  .menu button:hover {
    background: var(--accent);
    color: #fff;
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
    box-shadow: 0 0 0 1.5px var(--ai-3);
  }
  .ai-input :global(svg) {
    color: var(--ai-3);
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
    font-size: 11.5px;
    color: var(--text-3);
    white-space: nowrap;
  }
  .closing {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 14px;
    background: color-mix(in srgb, var(--accent) 10%, transparent);
    border-bottom: 0.5px solid var(--separator);
    font-size: 12.5px;
  }
  .closing span {
    flex: 1;
    font-weight: 500;
  }
  .btn.danger {
    color: var(--danger);
  }
  .from {
    flex: 1;
    appearance: none;
    -webkit-appearance: none;
    cursor: pointer;
    border: 0;
    outline: none;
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
    color: var(--text-3);
    font-size: 11px;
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
