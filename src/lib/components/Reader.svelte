<script lang="ts">
  import { app } from "#lib/state.svelte.js";
  import { api, displayName, errorText, msgKey, type Contact } from "#lib/api.js";
  import { fileSize, initials, longDate, misleadingName, safeName, shortDate } from "#lib/format.js";
  import Icon from "./Icon.svelte";
  import MailBody from "./MailBody.svelte";
  import ContextMenu from "./ContextMenu.svelte";
  import { exportItems, moveToItems, pickedMenuItems, pickedRole } from "#lib/menus.js";
  import { t, tn } from "#lib/i18n/index.js";

  /** two or more messages selected: the toolbar acts on all of them */
  let multi = $derived(app.multi);
  let m = $derived(multi ? null : app.message);
  let role = $derived(multi ? pickedRole() : m ? app.folderOf(m.account, m.folder)?.role : null);
  let anyUnread = $derived(app.pickedMessages.some((x) => !x.seen));
  let anyUnflagged = $derived(app.pickedMessages.some((x) => !x.flagged));
  let more = $state<{ x: number; y: number } | null>(null);
  let exportMenu = $state<{ x: number; y: number } | null>(null);
  let can = $derived(!!m || multi);
  let flagged = $derived(multi ? !anyUnflagged : !!m?.flagged);
  let isDraft = $derived(!!m && (m.draft || role === "drafts"));
  let showThread = $state(false);
  $effect(() => {
    // conversation closed on every message change
    void app.selected;
    showThread = false;
  });

  let moveMenu = $state<{ x: number; y: number } | null>(null);
  /** the open message's account, its mark and its folder, for the line under the title */
  let account = $derived.by(() => {
    if (!m) return null;
    const live = app.accounts.filter((a) => a.hasSecret);
    const i = live.findIndex((a) => a.id === m!.account);
    const a = live[i];
    return a ? { name: a.name || a.email, email: a.email, mark: app.colors[a.id] ?? `var(--acct-${(i % 6) + 1})` } : null;
  });
  let folderName = $derived(m ? (app.folderOf(m.account, m.folder)?.name ?? m.folder) : "");
  let firstName = $derived(m ? displayName(m.from).split(/\s+/)[0] : "");
  const at = (e: MouseEvent) => {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    return { x: r.left, y: r.bottom + 4 };
  };

  function list(cs: Contact[]) {
    return cs.map((c) => displayName(c)).join(", ");
  }

  async function download(index: number) {
    if (!m) return;
    try {
      const path = await api.saveAttachment(m.account, m.folder, m.uid, index);
      app.notify(t("Saved in {0}", path));
    } catch (e) {
      app.notify(errorText(e), "error");
    }
  }
</script>

<section class="reader">
  <header role="toolbar" aria-label={t("Message actions")}>
    {#if isDraft}
      <button class="tb-btn labeled" title={t("Edit draft")} onclick={() => m && app.editDraft(m)}>
        <Icon name="compose" size={15} /><span>{t("Edit draft")}</span>
      </button>
    {/if}
    {#if role !== "archive" && role !== "all"}
      <button class="tb-btn labeled" title={t("Archive (E)")} disabled={!can} onclick={() => (multi ? app.pickedMoveTo("archive") : m && app.moveTo(m, "archive"))}>
        <Icon name="archive" size={15} /><span>{t("Archive")}</span>
      </button>
    {/if}
    <button class="tb-btn labeled" title={t("Move to")} disabled={!m} onclick={(e) => (moveMenu = at(e))}>
      <Icon name="folder" size={15} /><span>{t("Move")}</span>
    </button>
    <button class="tb-btn" class:flagged title={t("Flag (L)")} aria-label={t("Flag")} disabled={!can} onclick={() => (multi ? app.pickedFlag("flagged", anyUnflagged) : m && app.toggleFlag(m))}>
      <Icon name="flag" size={15} fill={flagged} />
    </button>
    <button class="tb-btn" title={t("Delete (Del)")} aria-label={t("Delete")} disabled={!can || role === "trash"} onclick={() => (multi ? app.pickedMoveTo("trash") : m && app.moveTo(m, "trash"))}>
      <Icon name="trash" size={15} />
    </button>
    {#if role !== "junk"}
      <button class="tb-btn" title={t("Move to Junk")} aria-label={t("Junk")} disabled={!can} onclick={() => (multi ? app.pickedMoveTo("junk") : m && app.moveTo(m, "junk"))}>
        <Icon name="junk" size={15} />
      </button>
    {/if}
    <span class="drag"></span>
    <button class="tb-btn" title={t("Export (PDF, .eml)")} aria-label={t("Export")} disabled={!can} onclick={(e) => (exportMenu = at(e))}>
      <Icon name="download" size={15} />
    </button>
    <button class="tb-btn labeled" class:on={app.aiOpen} title={t("AI Assistant (Ctrl+J)")} onclick={() => (app.aiOpen = !app.aiOpen)}>
      <Icon name="sparkles" size={15} /><span>{t("Assistant")}</span>
    </button>
  </header>

  <div class="scroll">
    {#if multi}
      {@const n = app.pickedMessages.length}
      <div class="placeholder picked">
        <div class="stack" aria-hidden="true"><span></span><span></span><span><Icon name="envelope" size={30} /></span></div>
        <p class="count">{tn("{0} message selected", "{0} messages selected", n)}</p>
        <div class="actions">
          <button class="btn" onclick={() => app.pickedFlag("seen", anyUnread)}>
            <Icon name={anyUnread ? "envelopeOpen" : "envelope"} size={14} />{anyUnread ? t("Mark as read") : t("Mark as unread")}
          </button>
          {#if role !== "archive" && role !== "all"}
            <button class="btn" onclick={() => app.pickedMoveTo("archive")}><Icon name="archive" size={14} />{t("Archive")}</button>
          {/if}
          <button class="btn danger" disabled={role === "trash"} onclick={() => app.pickedMoveTo("trash")}><Icon name="trash" size={14} />{t("Delete")}</button>
          <button class="btn" onclick={(e) => (more = at(e))}>{t("More…")}</button>
        </div>
        <button class="link" onclick={() => app.clearPicked()}>{t("Deselect all")} <kbd>Esc</kbd></button>
      </div>
    {:else if m}
      {#key msgKey(m)}
      <article class="message-in">
        <h1 class="subject">{m.subject || t("(no subject)")}</h1>
        <div class="meta">
          {#if account}
            <span class="acct"><span class="mark" style:background={account.mark}></span>{account.name}</span>
            <span>{account.email}</span>
          {/if}
          <span class="chip">{folderName}</span>
        </div>

        {#each app.thread as th (msgKey(th))}
          <button class="card folded" onclick={() => app.select(th)}>
            <span class="avatar">{initials(displayName(th.from))}</span>
            <span class="fold-text">
              <span class="name">{displayName(th.from)}</span>
              <span class="snippet">{th.preview || th.subject}</span>
            </span>
            <span class="when">{shortDate(th.date)}</span>
            <span class="chev"><Icon name="chevronRight" size={13} /></span>
          </button>
        {/each}

        <section class="card open">
          <div class="head">
            <span class="avatar">{initials(displayName(m.from))}</span>
            <div class="who">
              <div class="name">{displayName(m.from)} <span class="addr">{m.from?.address ?? ""}</span></div>
              <div class="rcpt">
                {t("To:")} {list(m.to)}{#if m.cc.length} · Cc: {list(m.cc)}{/if}
              </div>
            </div>
            <button class="tb-btn" title={t("Reply (Ctrl+R)")} aria-label={t("Reply")} onclick={() => m && app.reply(m)}><Icon name="reply" size={15} /></button>
            <button class="tb-btn" title={t("Reply All (Ctrl+Shift+R)")} aria-label={t("Reply All")} onclick={() => m && app.reply(m, true)}><Icon name="replyAll" size={15} /></button>
            <button class="tb-btn" title={t("Forward (Ctrl+Shift+F)")} aria-label={t("Forward")} onclick={() => m && app.forward(m)}><Icon name="forward" size={15} /></button>
            <span class="when" title={longDate(m.date)}>{shortDate(m.date)}</span>
          </div>
          {#if m.from}
            {@const fake = misleadingName(m.from.name, m.from.address)}
            {#if fake}
              <div class="warn" role="alert"><Icon name="junk" size={13} /> {t("The name shows “{0}” but the real sender is {1}", fake, m.from.address)}</div>
            {/if}
          {/if}
          <div class="body">
            <MailBody html={m.html} text={m.text} inline={m.inline} source={{ account: m.account, folder: m.folder, uid: m.uid }} sender={m.from?.address ?? null} verified={m.senderVerified} />
          </div>
          {#if m.attachments.length}
            <div class="attachments">
              {#each m.attachments as a (a.index)}
                <button class="att" title={t("Save {0}", safeName(a.name))} onclick={() => download(a.index)}>
                  <Icon name="paperclip" size={15} />
                  <span class="att-text"><span class="att-name">{safeName(a.name)}</span><span class="att-size">{fileSize(a.size)}</span></span>
                  <Icon name="download" size={14} />
                </button>
              {/each}
            </div>
          {/if}
        </section>

        <div class="card replybar">
          <button class="reply-to" onclick={() => m && app.reply(m)}>{t("Reply to {0}", firstName || t("sender"))}</button>
          <button class="tb-btn labeled" onclick={() => m && app.reply(m, true)}><Icon name="replyAll" size={14} /><span>{t("Reply All")}</span></button>
          <button class="tb-btn labeled" onclick={() => m && app.forward(m)}><Icon name="forward" size={14} /><span>{t("Forward")}</span></button>
        </div>
      </article>
      {/key}
    {:else if app.loadingMessage}
      <div class="placeholder"><div class="spinner"></div></div>
    {:else}
      <div class="placeholder">
        <div class="crow">
          <img src="/favicon.png" alt="" />
        </div>
        <p>{t("No message selected")}</p>
        <p class="hint"><kbd>J</kbd> <kbd>K</kbd> {t("to move")} · <kbd>Ctrl K</kbd> {t("for every command")}</p>
      </div>
    {/if}
  </div>
</section>

{#if moveMenu && m}
  <ContextMenu x={moveMenu.x} y={moveMenu.y} items={moveToItems(m.account, m.folder, (path) => m && app.moveToFolder(m, path))} onclose={() => (moveMenu = null)} />
{/if}

{#if exportMenu && (m || multi)}
  {@const items = multi
    ? [
        { label: t("PDF (one file)…"), icon: "download", hint: "Ctrl+P", action: () => app.exportPdf(app.pickedMessages) },
        { label: t("Original messages (.eml)…"), icon: "envelope", action: () => app.pickedExportEml() },
      ]
    : exportItems(m!)}
  <ContextMenu x={exportMenu.x} y={exportMenu.y} {items} onclose={() => (exportMenu = null)} />
{/if}

{#if more && multi}
  <ContextMenu x={more.x} y={more.y} items={pickedMenuItems()} onclose={() => (more = null)} />
{/if}

<style>
  .picked .stack {
    position: relative;
    width: 76px;
    height: 64px;
  }
  .picked .stack span {
    position: absolute;
    inset: 6px 8px 0;
    border-radius: 10px;
    background: var(--bg-input);
    box-shadow: inset 0 0 0 0.5px var(--separator-strong), 0 1px 3px rgba(0, 0, 0, 0.08);
    display: flex;
    align-items: center;
    justify-content: center;
    color: var(--accent);
  }
  .picked .stack span:nth-child(1) {
    transform: rotate(-8deg) translate(-6px, 2px);
  }
  .picked .stack span:nth-child(2) {
    transform: rotate(6deg) translate(6px, 1px);
  }
  .picked .stack span:nth-child(3) {
    background: var(--bg);
  }
  .picked .count {
    font-size: 17px;
    font-weight: 600;
    color: var(--text);
  }
  .picked .actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
    max-width: 420px;
  }
  .picked .btn {
    color: var(--text);
  }
  .picked .btn.danger {
    color: var(--danger, #e5484d);
  }
  .picked .link {
    font-size: 12px;
    color: var(--text-3);
  }
  .picked .link:hover {
    color: var(--text-2);
  }
  .picked kbd {
    font: inherit;
    padding: 0 5px;
    border-radius: 4px;
    box-shadow: inset 0 0 0 0.5px var(--separator-strong);
  }
  .reader {
    display: flex;
    flex-direction: column;
    height: 100%;
    background: var(--island);
  }
  header {
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 10px 16px 6px;
  }
  .tb-btn {
    height: 28px;
  }
  .tb-btn.labeled {
    gap: 6px;
    padding: 0 9px;
    color: var(--text);
  }
  .tb-btn.labeled.on {
    color: var(--accent-text);
  }
  .drag {
    flex: 1;
    align-self: stretch;
  }
  .flagged {
    color: var(--flag);
  }
  .scroll {
    flex: 1;
    overflow-y: auto;
    padding: 6px 32px 32px;
  }
  article {
    max-width: 820px;
    margin: 0 auto;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .subject {
    margin: 6px 0 0;
    font-size: 20px;
    line-height: 28px;
    font-weight: 600;
    letter-spacing: -0.01em;
    user-select: text;
    -webkit-user-select: text;
  }
  .meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-bottom: 12px;
    font-size: 12px;
    color: var(--text-2);
  }
  .acct {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--text);
    font-weight: 500;
  }
  .mark {
    width: 6px;
    height: 6px;
    border-radius: 50%;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    height: 20px;
    padding: 0 7px;
    border-radius: 6px;
    background: var(--bg-hover);
    color: var(--text);
  }
  .card {
    border-radius: 12px;
    background: var(--card);
    box-shadow: var(--shadow-card);
  }
  .folded {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px 16px;
    text-align: left;
    transition: background 0.12s;
  }
  .folded:hover {
    background: var(--bg-selected-muted);
  }
  .fold-text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .fold-text .name {
    font-weight: 600;
  }
  .snippet {
    color: var(--text-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .when {
    flex: none;
    font-size: 12px;
    color: var(--text-2);
    font-variant-numeric: tabular-nums;
  }
  .chev {
    display: flex;
    color: var(--text-2);
  }
  .avatar {
    flex: none;
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border-radius: 50%;
    background: var(--bg-selected-muted);
    color: var(--text);
    font-size: 11px;
    font-weight: 600;
  }
  .open {
    padding: 14px 16px 16px;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  .who {
    flex: 1;
    min-width: 0;
    margin-left: 8px;
  }
  .who .name {
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .addr {
    font-weight: 400;
    color: var(--text-2);
    font-size: 12px;
  }
  .rcpt {
    font-size: 12px;
    color: var(--text-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .head .when {
    margin-left: 6px;
  }
  .warn {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 12px 0 0 40px;
    padding: 8px 10px;
    border-radius: 8px;
    background: var(--danger-soft);
    color: var(--danger);
    font-size: 12px;
    font-weight: 500;
  }
  .body {
    margin: 14px 0 0 40px;
  }
  .attachments {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin: 16px 0 0 40px;
  }
  .att {
    display: flex;
    align-items: center;
    gap: 10px;
    max-width: 280px;
    padding: 10px 12px;
    border-radius: 12px;
    box-shadow: var(--shadow-card);
    color: var(--text-2);
    text-align: left;
  }
  .att:hover {
    background: var(--bg-hover);
  }
  .att-text {
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .att-name {
    color: var(--text);
    font-weight: 500;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .att-size {
    font-size: 12px;
  }
  .replybar {
    display: flex;
    align-items: center;
    gap: 4px;
    margin-top: 8px;
    padding: 6px 8px 6px 6px;
  }
  .reply-to {
    flex: 1;
    height: 32px;
    padding: 0 10px;
    border-radius: 8px;
    text-align: left;
    color: var(--text-2);
  }
  .reply-to:hover {
    background: var(--bg-hover);
  }
  .placeholder {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    color: var(--text-2);
    font-size: 14px;
  }
  .placeholder p {
    margin: 0;
  }
  .placeholder .hint {
    font-size: 12px;
    color: var(--text-3);
  }
  .crow img {
    width: 56px;
    height: 56px;
    opacity: 0.5;
    filter: grayscale(1);
  }
</style>
