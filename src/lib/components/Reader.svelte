<script lang="ts">
  import { app } from "#lib/state.svelte.js";
  import { api, displayName, errorText, msgKey, type Contact } from "#lib/api.js";
  import { avatarColor, fileSize, initials, longDate, misleadingName, safeName, shortDate } from "#lib/format.js";
  import Icon from "./Icon.svelte";
  import MailBody from "./MailBody.svelte";
  import { t, tn } from "#lib/i18n/index.js";

  let m = $derived(app.message);
  let role = $derived(m ? app.folderOf(m.account, m.folder)?.role : null);
  let isDraft = $derived(!!m && (m.draft || role === "drafts"));
  let showThread = $state(false);
  $effect(() => {
    // conversation closed on every message change
    void app.selected;
    showThread = false;
  });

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
  <header>
    <div class="group">
      {#if isDraft}
        <button class="tb-btn edit" title={t("Edit draft")} aria-label={t("Edit draft")} onclick={() => m && app.editDraft(m)}>
          <Icon name="compose" size={18} />
        </button>
      {/if}
      <button class="tb-btn" title={t("Reply (Ctrl+R)")} aria-label={t("Reply")} disabled={!m} onclick={() => m && app.reply(m)}>
        <Icon name="reply" size={18} />
      </button>
      <button class="tb-btn" title={t("Reply All (Ctrl+Shift+R)")} aria-label={t("Reply All")} disabled={!m} onclick={() => m && app.reply(m, true)}>
        <Icon name="replyAll" size={18} />
      </button>
      <button class="tb-btn" title={t("Forward (Ctrl+Shift+F)")} aria-label={t("Forward")} disabled={!m} onclick={() => m && app.forward(m)}>
        <Icon name="forward" size={18} />
      </button>
    </div>
    <div class="sep"></div>
    <div class="group">
      {#if role !== "archive" && role !== "all"}
        <button class="tb-btn" title={t("Archive")} aria-label={t("Archive")} disabled={!m} onclick={() => m && app.moveTo(m, "archive")}>
          <Icon name="archive" size={18} />
        </button>
      {/if}
      <button class="tb-btn" title={t("Delete (Del)")} aria-label={t("Delete")} disabled={!m || role === "trash"} onclick={() => m && app.moveTo(m, "trash")}>
        <Icon name="trash" size={18} />
      </button>
      {#if role !== "junk"}
        <button class="tb-btn" title={t("Move to Junk")} aria-label={t("Junk")} disabled={!m} onclick={() => m && app.moveTo(m, "junk")}>
          <Icon name="junk" size={18} />
        </button>
      {/if}
      <button class="tb-btn" class:flagged={m?.flagged} title={t("Flag")} aria-label={t("Flag")} disabled={!m} onclick={() => m && app.toggleFlag(m)}>
        <Icon name="flag" size={18} fill={m?.flagged} />
      </button>
    </div>
    <div class="drag"></div>
    <button class="ai-btn" class:on={app.aiOpen} title={t("AI Assistant (Ctrl+J)")} onclick={() => (app.aiOpen = !app.aiOpen)}>
      <Icon name="sparkles" size={16} />
      <span>{t("Assistant")}</span>
    </button>
  </header>

  <div class="scroll">
    {#if m}
      {#key msgKey(m)}
      <article class="message-in">
        <div class="head">
          <div class="avatar" style:background={avatarColor(m.from?.address ?? "?")}>
            {initials(displayName(m.from))}
          </div>
          <div class="who">
            <div class="row1">
              <span class="name">{displayName(m.from)}</span>
              <span class="date">{longDate(m.date)}</span>
            </div>
            {#if m.from}
              <div class="addr">{m.from.address}</div>
              {@const fake = misleadingName(m.from.name, m.from.address)}
              {#if fake}
                <div class="warn"><Icon name="junk" size={12} /> {t("The name shows “{0}” but the real sender is {1}", fake, m.from.address)}</div>
              {/if}
            {/if}
            <div class="subject">{m.subject || t("(no subject)")}</div>
            <div class="rcpt">
              <span class="k">{t("To:")}</span> {list(m.to)}
              {#if m.cc.length}<br /><span class="k">Cc:</span> {list(m.cc)}{/if}
            </div>
          </div>
        </div>

        {#if app.thread.length}
          <div class="thread">
            <button class="thread-head" onclick={() => (showThread = !showThread)}>
              <Icon name="chevronDown" size={12} />
              {t("Conversation")} · {tn("{0} message", "{0} messages", app.thread.length + 1)}
            </button>
            {#if showThread}
              {#each app.thread as t (msgKey(t))}
                <button class="thread-item" onclick={() => app.select(t)}>
                  <span class="t-from">{displayName(t.from)}</span>
                  <span class="t-subj">{t.preview || t.subject}</span>
                  <span class="t-date">{shortDate(t.date)}</span>
                </button>
              {/each}
            {/if}
          </div>
        {/if}

        {#if m.attachments.length}
          <div class="attachments">
            {#each m.attachments as a (a.index)}
              <button class="att" title={t("Save {0}", safeName(a.name))} onclick={() => download(a.index)}>
                <Icon name="paperclip" size={14} />
                <span class="att-name">{safeName(a.name)}</span>
                <span class="att-size">{fileSize(a.size)}</span>
                <Icon name="download" size={14} />
              </button>
            {/each}
          </div>
        {/if}

        <div class="body">
          <MailBody html={m.html} text={m.text} inline={m.inline} source={{ account: m.account, folder: m.folder, uid: m.uid }} sender={m.from?.address ?? null} verified={m.senderVerified} />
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
      </div>
    {/if}
  </div>
</section>

<style>
  .thread {
    margin: 0 0 14px;
    border-radius: 10px;
    background: var(--bg-input);
    overflow: hidden;
  }
  .thread-head {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    padding: 7px 12px;
    font-size: 12px;
    font-weight: 600;
    color: var(--text-2);
    text-align: left;
  }
  .thread-item {
    display: grid;
    grid-template-columns: 140px 1fr auto;
    gap: 10px;
    width: 100%;
    padding: 6px 12px;
    font-size: 12.5px;
    text-align: left;
    border-top: 0.5px solid var(--separator);
  }
  .thread-item:hover {
    background: var(--bg-hover);
  }
  .t-from {
    font-weight: 600;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .t-subj {
    color: var(--text-2);
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .t-date {
    color: var(--text-3);
    font-size: 11.5px;
  }
  .tb-btn.edit {
    color: var(--accent);
  }
  .reader {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-width: 0;
    background: var(--bg);
  }
  header {
    height: 52px;
    flex-shrink: 0;
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 0 12px;
    border-bottom: 0.5px solid var(--separator);
  }
  .group {
    display: flex;
    gap: 2px;
  }
  .sep {
    width: 0.5px;
    height: 18px;
    background: var(--separator-strong);
    margin: 0 6px;
  }
  .drag {
    flex: 1;
    align-self: stretch;
  }
  .flagged {
    color: var(--flag) !important;
  }
  .ai-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 11px 0 9px;
    border-radius: 14px;
    font-weight: 500;
    color: var(--text);
    background: var(--bg-input);
    box-shadow: inset 0 0 0 0.5px var(--separator-strong);
  }
  .ai-btn :global(svg) {
    color: var(--ai-3);
  }
  .ai-btn.on {
    color: #fff;
    background: linear-gradient(110deg, var(--ai-1), var(--ai-2) 35%, var(--ai-3) 70%, var(--ai-4));
    box-shadow: none;
  }
  .ai-btn.on :global(svg) {
    color: #fff;
  }
  .scroll {
    flex: 1;
    overflow-y: auto;
  }
  article {
    max-width: 860px;
    margin: 0 auto;
    padding: 22px 28px 60px;
  }
  .head {
    display: flex;
    gap: 12px;
    padding-bottom: 16px;
    border-bottom: 0.5px solid var(--separator);
    user-select: text;
    -webkit-user-select: text;
  }
  .avatar {
    width: 40px;
    height: 40px;
    border-radius: 50%;
    flex-shrink: 0;
    display: grid;
    place-items: center;
    color: #fff;
    font-weight: 600;
    font-size: 15px;
    background-image: linear-gradient(180deg, rgba(255, 255, 255, 0.18), rgba(0, 0, 0, 0.08)) !important;
  }
  .who {
    flex: 1;
    min-width: 0;
  }
  .row1 {
    display: flex;
    align-items: baseline;
    gap: 10px;
  }
  .name {
    flex: 1;
    font-weight: 700;
    font-size: 14px;
  }
  .date {
    font-size: 12px;
    color: var(--text-2);
    white-space: nowrap;
  }
  .addr {
    font-size: 12px;
    color: var(--text-2);
    user-select: text;
    -webkit-user-select: text;
  }
  .warn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    margin-top: 4px;
    padding: 2px 8px;
    border-radius: 6px;
    font-size: 11.5px;
    color: var(--danger);
    background: color-mix(in srgb, var(--danger) 12%, transparent);
  }
  .subject {
    font-size: 13px;
    font-weight: 500;
    margin-top: 2px;
  }
  .rcpt {
    font-size: 12px;
    color: var(--text-2);
    margin-top: 3px;
  }
  .k {
    color: var(--text-3);
  }
  .attachments {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    padding: 14px 0 0;
  }
  .att {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    max-width: 280px;
    height: 30px;
    padding: 0 10px;
    border-radius: 8px;
    background: var(--bg-input);
    color: var(--text-2);
  }
  .att:hover {
    background: var(--bg-selected-muted);
  }
  .att-name {
    color: var(--text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .att-size {
    font-size: 11px;
  }
  .body {
    padding-top: 18px;
  }
  .placeholder {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 14px;
    color: var(--text-3);
    font-size: 15px;
  }
  .crow img {
    width: 72px;
    height: 72px;
    opacity: 0.25;
    filter: grayscale(1);
  }
  .placeholder p {
    margin: 0;
  }
</style>
