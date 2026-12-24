<script lang="ts">
  import { app } from "#lib/state.svelte.js";
  import { slide } from "svelte/transition";
  import { api, displayName, errorText, msgKey, type Contact, type FullMessage } from "#lib/api.js";
  import { fileSize, initials, longDate, misleadingName, safeName, shortDate } from "#lib/format.js";
  import Icon from "./Icon.svelte";
  import MailBody from "./MailBody.svelte";
  import Unfold from "./Unfold.svelte";
  import { motionMs } from "#lib/motion.js";
  import ContextMenu from "./ContextMenu.svelte";
  import { exportItems, moveToItems, pickedMenuItems, pickedRole } from "#lib/menus.js";
  import { t, tn } from "#lib/i18n/index.js";

  /** two or more messages selected: the toolbar acts on all of them */
  let multi = $derived(app.multi);
  let m = $derived(multi ? null : app.message);
  /** The top of the card. While the message loads it is already there, from what the list knows. */
  let head = $derived(m ?? (multi || !app.loadingMessage ? null : app.opening));
  let cc = $derived(m?.cc ?? []);
  /** what the toolbar acts on: the selected message, also while its text loads */
  let target = $derived(app.target);
  let role = $derived(multi ? pickedRole() : target ? app.folderOf(target.account, target.folder)?.role : null);
  let anyUnread = $derived(app.pickedMessages.some((x) => !x.seen));
  let anyUnflagged = $derived(app.pickedMessages.some((x) => !x.flagged));
  let more = $state<{ x: number; y: number } | null>(null);
  let exportMenu = $state<{ x: number; y: number } | null>(null);
  let can = $derived(!!target || multi);
  let flagged = $derived(multi ? !anyUnflagged : !!app.targetFlags?.flagged);
  let isDraft = $derived(!!target && (role === "drafts" || !!app.current?.draft));
  /** every recipient, with the addresses */
  let allTo = $state(false);
  $effect(() => {
    void app.selected;
    allTo = false;
  });

  let moveMenu = $state<{ x: number; y: number } | null>(null);
  /** the open message's account, its mark and its folder, for the line under the title */
  let account = $derived.by(() => {
    const a = head && app.account(head.account);
    return a ? { name: a.name || a.email, email: a.email, mark: app.markOf(a.id).color } : null;
  });
  let folderName = $derived(head ? (app.folderOf(head.account, head.folder)?.name ?? head.folder) : "");
  let firstName = $derived(head ? displayName(head.from).split(/\s+/)[0] : "");
  /** Reply and forward: the message on screen, or the one that is opening once it is here. */
  const act = (f: (full: FullMessage) => void) => (m ? f(m) : void app.withFull(target, f));
  const keys = (all: boolean) => app.replyKeys(all).map((k) => (k === "Shift" ? t("Shift") : k)).join("+");
  /** the bar under the message does what Ctrl+R does; the button beside it the other */
  let toAll = $derived(app.repliesToAll(false));
  const at = (e: MouseEvent) => {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    return { x: r.left, y: r.bottom + 4 };
  };

  function list(cs: Contact[], full: boolean) {
    return cs.map((c) => (full && c.name ? `${c.name} <${c.address}>` : full ? c.address : displayName(c))).join(", ");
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
  <header role="group" aria-label={t("Message actions")}>
    {#if isDraft}
      <button class="tb-btn labeled" title={t("Edit draft")} onclick={() => app.withFull(target, (x) => app.editDraft(x))}>
        <Icon name="compose" size={15} /><span>{t("Edit draft")}</span>
      </button>
    {/if}
    {#if role !== "archive" && role !== "all"}
      <button class="tb-btn labeled" title={app.tip(t("Archive (E)"))} aria-label={t("verb|Archive")} disabled={!can} onclick={() => (multi ? app.pickedMoveTo("archive") : target && app.moveTo(target, "archive"))}>
        <Icon name="archive" size={15} /><span>{t("verb|Archive")}</span>
      </button>
    {/if}
    <button class="tb-btn labeled" title={app.tip(t("Move to folder (V)"))} aria-label={t("Move")} aria-haspopup="menu" disabled={!target} onclick={(e) => (moveMenu = at(e))}>
      <Icon name="folder" size={15} /><span>{t("Move")}</span>
    </button>
    <button class="tb-btn" class:flagged title={app.tip(flagged ? t("Unflag (L)") : t("Flag (L)"))} aria-label={t("Flag")} aria-pressed={flagged} disabled={!can} onclick={() => (multi ? app.pickedFlag("flagged", anyUnflagged) : target && app.toggleFlag(target))}>
      <Icon name="flag" size={15} fill={flagged} />
    </button>
    <button class="tb-btn" title={t("Delete (Del)")} aria-label={t("Delete")} disabled={!can || role === "trash"} onclick={() => (multi ? app.pickedMoveTo("trash") : target && app.moveTo(target, "trash"))}>
      <Icon name="trash" size={15} />
    </button>
    {#if role !== "junk"}
      <button class="tb-btn" title={t("Move to Junk")} aria-label={t("Move to Junk")} disabled={!can} onclick={() => (multi ? app.pickedMoveTo("junk") : target && app.moveTo(target, "junk"))}>
        <Icon name="junk" size={15} />
      </button>
    {/if}
    <span class="drag"></span>
    <button class="tb-btn" title={t("Export (PDF, .eml)")} aria-label={t("Export")} aria-haspopup="menu" disabled={!can} onclick={(e) => (exportMenu = at(e))}>
      <Icon name="download" size={15} />
    </button>
    <button class="tb-btn labeled" class:on={app.aiOpen} aria-label={t("Assistant")} aria-pressed={app.aiOpen} title={app.config?.providers.length ? t("AI Assistant (Ctrl+J)") : t("Set up the assistant (Ctrl+J)")} onclick={() => (app.aiOpen = !app.aiOpen)}>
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
            <button class="btn" onclick={() => app.pickedMoveTo("archive")}><Icon name="archive" size={14} />{t("verb|Archive")}</button>
          {/if}
          <button class="btn danger" disabled={role === "trash"} onclick={() => app.pickedMoveTo("trash")}><Icon name="trash" size={14} />{t("Delete")}</button>
          <button class="btn" onclick={(e) => (more = at(e))}>{t("More…")}</button>
        </div>
        <button class="link" onclick={() => app.clearPicked()}>{t("Deselect all")} <kbd>Esc</kbd></button>
      </div>
    {:else if head}
      {#key msgKey(head)}
      <article class="message-in" aria-busy={!m}>
        <h1 class="subject">{head.subject || t("(no subject)")}</h1>
        <div class="meta">
          {#if account}
            <span class="acct"><span class="mark" style:background={account.mark}></span>{account.name}</span>
            <span>{account.email}</span>
          {/if}
          <span class="chip">{folderName}</span>
        </div>

        {#each app.thread as th (msgKey(th))}
          <button class="card folded" in:slide={{ duration: motionMs("normal") }} onclick={() => app.select(th)}>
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
            <span class="avatar">{initials(displayName(head.from))}</span>
            <div class="who">
              <div class="name">{displayName(head.from)} <span class="addr">{head.from?.address ?? ""}</span></div>
              <button class="rcpt" class:all={allTo} aria-expanded={allTo} title={allTo ? undefined : t("Show every recipient")} onclick={() => (allTo = !allTo)}>
                {t("To:")} {list(head.to, allTo) || t("No recipient")}{#if cc.length}{#if allTo}<br />{:else}{" · "}{/if}Cc: {list(cc, allTo)}{/if}
              </button>
            </div>
            <button class="tb-btn" title="{t("Reply")} ({keys(false)})" aria-label={t("Reply")} onclick={() => act((x) => app.reply(x))}><Icon name="reply" size={15} /></button>
            <button class="tb-btn" title="{t("Reply All")} ({keys(true)})" aria-label={t("Reply All")} onclick={() => act((x) => app.reply(x, true))}><Icon name="replyAll" size={15} /></button>
            <button class="tb-btn" title={t("Forward (Ctrl+Shift+F)")} aria-label={t("Forward")} onclick={() => act((x) => app.forward(x))}><Icon name="forward" size={15} /></button>
            <span class="when" title={longDate(head.date)}>{shortDate(head.date)}</span>
          </div>
          {#if head.from}
            {@const fake = misleadingName(head.from.name, head.from.address)}
            {#if fake}
              <div class="warn" role="alert"><Icon name="junk" size={13} /> {t("The name shows “{0}” but the real sender is {1}", fake, head.from.address)}</div>
            {/if}
          {/if}
          {#if !m}<span class="sr-only" role="status">{t("Loading the message…")}</span>{/if}
          <div class="under">
            <Unfold>
              {#snippet children(laidOut)}
                {#if m}
                  <div class="body">
                    <MailBody html={m.html} text={m.text} inline={m.inline} source={{ account: m.account, folder: m.folder, uid: m.uid }} sender={m.from?.address ?? null} verified={m.senderVerified} onready={laidOut} />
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
                {/if}
              {/snippet}
            </Unfold>
          </div>
        </section>

        <div class="card replybar">
          <button class="reply-to" onclick={() => act((x) => app.reply(x, toAll))}>{toAll ? t("Reply to everyone") : t("Reply to {0}", firstName || t("sender"))}</button>
          <button class="tb-btn labeled" onclick={() => act((x) => app.reply(x, !toAll))}><Icon name={toAll ? "reply" : "replyAll"} size={14} /><span>{toAll ? t("Reply") : t("Reply All")}</span></button>
          <button class="tb-btn labeled" onclick={() => act((x) => app.forward(x))}><Icon name="forward" size={14} /><span>{t("Forward")}</span></button>
        </div>
      </article>
      {/key}
    {:else if app.messageError && target}
      <div class="placeholder" role="alert">
        <span class="trouble"><Icon name="junk" size={26} /></span>
        <p class="what">{t("This message could not be opened")}</p>
        <p class="why">{app.messageError}</p>
        <button class="btn" onclick={() => target && app.select(target)}><Icon name="refresh" size={14} />{t("Try again")}</button>
      </div>
    {:else if app.loadingMessage}
      <div class="placeholder" role="status"><div class="spinner"></div><span class="sr-only">{t("Loading the message…")}</span></div>
    {:else}
      <div class="placeholder">
        <div class="crow">
          <img src="/favicon.png" alt="" />
        </div>
        <p>{t("No message selected")}</p>
        <p class="hint"><kbd>{app.letters ? "J" : "↓"}</kbd> <kbd>{app.letters ? "K" : "↑"}</kbd> {t("to move")} · <kbd>Ctrl K</kbd> {t("for every command")}</p>
      </div>
    {/if}
  </div>
</section>

{#if moveMenu && target}
  {@const to = target}
  <ContextMenu x={moveMenu.x} y={moveMenu.y} items={moveToItems(to.account, to.folder, (path) => app.moveToFolder(to, path))} onclose={() => (moveMenu = null)} />
{/if}

{#if exportMenu && can}
  {@const items = multi
    ? [
        { label: t("PDF (one file)…"), icon: "download", hint: "Ctrl+P", action: () => app.exportPdf(app.pickedMessages) },
        { label: t("Original messages (.eml)…"), icon: "envelope", action: () => app.pickedExportEml() },
      ]
    : exportItems(target!)}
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
    box-shadow: inset 0 0 0 1px var(--separator-strong);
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
    container-type: inline-size;
  }
  /* no room for the words: the icons stay, with their names as tooltips */
  @container (max-width: 520px) {
    .tb-btn.labeled {
      padding: 0 7px;
    }
    .tb-btn.labeled span {
      display: none;
    }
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
    /* the room of the scrollbar is always there (it shows only if needed): or a message that outgrows the
       pane while it opens would get narrower, and wrap again. WebKitGTK ignores scrollbar-gutter here. */
    overflow-y: scroll;
    padding: 6px clamp(14px, 4%, 32px) 32px;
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
    transition: background-color var(--motion-leave);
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
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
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
  /* As tall as the email, tens of thousands of pixels: without the GPU the engine draws a blurred shadow
     again, whole, at every frame of a scroll (33 ms on a large window). Only the ring, which costs nothing. */
  .open {
    box-shadow: var(--shadow-tall);
    padding: 14px 16px 16px;
    /* in line with the sender's name; at the edge if the card is under 520 px */
    --under-name: clamp(0px, (100% - 520px) * 999, 40px);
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
    display: block;
    max-width: 100%;
    border-radius: 4px;
    font-size: 12px;
    line-height: 18px;
    text-align: left;
    color: var(--text-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .rcpt:hover {
    color: var(--text);
  }
  .rcpt.all {
    max-height: 160px;
    overflow-y: auto;
    white-space: normal;
    overflow-wrap: anywhere;
    user-select: text;
    -webkit-user-select: text;
  }
  .head .when {
    margin-left: 6px;
  }
  .warn {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 12px 0 0 var(--under-name);
    padding: 8px 10px;
    border-radius: 8px;
    background: var(--danger-soft);
    color: var(--danger);
    font-size: 12px;
    font-weight: 500;
  }
  .under {
    margin: 14px 0 0 var(--under-name);
  }
  .attachments {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    /* room for the edge of the cards while the message unfolds, and cuts what sticks out */
    padding: 1px 1px 8px;
    margin: 15px 0 -8px;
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
    transition: background-color var(--motion-leave);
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
    transition: background-color var(--motion-leave);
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
  .trouble {
    display: flex;
    color: var(--warning);
  }
  .placeholder .what {
    font-weight: 600;
    color: var(--text);
  }
  .placeholder .why {
    max-width: 440px;
    padding: 0 16px;
    font-size: 13px;
    text-align: center;
    overflow-wrap: anywhere;
    user-select: text;
    -webkit-user-select: text;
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
