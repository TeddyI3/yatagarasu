<script lang="ts">
  import "#lib/fonts.css";
  import "./app.css";
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { app } from "#lib/state.svelte.js";
  import type { AttachmentRef } from "#lib/api.js";
  import Sidebar from "#lib/components/Sidebar.svelte";
  import MessageList from "#lib/components/MessageList.svelte";
  import Reader from "#lib/components/Reader.svelte";
  import AiPanel from "#lib/components/AiPanel.svelte";
  import Composer from "#lib/components/Composer.svelte";
  import Settings from "#lib/components/Settings.svelte";
  import LinkConfirm from "#lib/components/LinkConfirm.svelte";
  import CalendarView from "#lib/components/CalendarView.svelte";
  import EventEditor from "#lib/components/EventEditor.svelte";
  import { cal } from "#lib/calendar.svelte.js";
  import { t } from "#lib/i18n/index.js";

  let searchInput = $state<HTMLInputElement>();

  // native title bar: "Inbox — 3 unread · Yatagarasu"
  $effect(() => {
    if (app.mode === "calendar") {
      getCurrentWindow().setTitle(`${t("Calendar")} · Yatagarasu`).catch(() => {});
      return;
    }
    const name = app.accounts.length ? app.viewTitle : null;
    const unread = app.viewUnread;
    const title = name ? `${name}${unread ? ` — ${t("{0} unread", unread)}` : ""} · Yatagarasu` : "Yatagarasu";
    getCurrentWindow().setTitle(title).catch(() => {});
  });

  onMount(() => {
    app.init().catch((e) => app.notify(String(e), "error"));
    // links clicked in emails: they arrive from on_new_window (Rust)
    const unlisten = [
      listen<string>("mail://open-link", (e) => app.requestOpenLink(e.payload)),
      // new or changed mail (IMAP IDLE, on the Rust side)
      listen<{ account: string }>("mail://changed", (e) => app.onServerChange(e.payload.account)),
      // IDLE connected or dropped: decides how much the periodic check is needed
      listen<{ account: string; ok: boolean }>("mail://idle", (e) => app.onIdleHealth(e.payload.account, e.payload.ok)),
      // files dropped on the window: registered by Rust, only tokens arrive here
      listen<AttachmentRef[]>("composer://files", (e) => {
        if (!app.settingsOpen) app.attach(e.payload);
      }),
    ];
    // safety net if IDLE is not available: a check every 10 minutes, but not
    // with the window hidden; when it comes back, if enough time has passed.
    // With a healthy IDLE the check comes down to the folder counters.
    let lastRefresh = Date.now();
    const refresh = () => {
      if (!app.accounts.length || app.search || app.loadingList) return;
      lastRefresh = Date.now();
      app.periodicRefresh();
    };
    const timer = setInterval(() => {
      if (!document.hidden) refresh();
    }, 600_000);
    const onVisible = () => {
      if (!document.hidden && Date.now() - lastRefresh > 300_000) refresh();
    };
    document.addEventListener("visibilitychange", onVisible);
    // updates: shortly after startup, then every 6 hours
    const firstCheck = setTimeout(() => app.checkUpdates(), 20_000);
    const updateTimer = setInterval(() => app.checkUpdates(), 6 * 3_600_000);
    // unhandled errors: into the diagnostics log, without bothering the user
    const onError = (e: ErrorEvent) => app.logError(`JS: ${e.message}`);
    const onRejection = (e: PromiseRejectionEvent) => app.logError(`JS: ${String(e.reason)}`);
    window.addEventListener("error", onError);
    window.addEventListener("unhandledrejection", onRejection);
    return () => {
      clearTimeout(firstCheck);
      clearInterval(updateTimer);
      window.removeEventListener("error", onError);
      window.removeEventListener("unhandledrejection", onRejection);
      clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisible);
      unlisten.forEach((u) => u.then((f) => f()));
    };
  });

  function typing(e: KeyboardEvent) {
    const el = e.target as HTMLElement;
    return el.tagName === "INPUT" || el.tagName === "TEXTAREA" || el.tagName === "SELECT" || el.isContentEditable;
  }

  function onKey(e: KeyboardEvent) {
    if (app.draft || app.settingsOpen || app.pendingLink || cal.editing) return;
    const mod = e.ctrlKey || e.metaKey;
    const k = e.key.toLowerCase();
    if (mod && k === "b") { e.preventDefault(); app.toggleSidebar(); return; }
    if (mod && k === "1") { e.preventDefault(); app.setMode("mail"); return; }
    if (mod && k === "2") { e.preventDefault(); app.setMode("calendar"); return; }
    if (app.mode === "calendar") return onCalendarKey(e, mod, k);
    // with a multi-selection the open message is hidden: no reply/forward,
    // and Delete, E, U and L act on all the selected messages
    const many = app.multi;
    const m = many ? null : app.message;
    const picked = app.pickedMessages;
    if (mod && k === "n") { e.preventDefault(); app.compose(); }
    else if (mod && e.shiftKey && k === "r") { e.preventDefault(); if (m) app.reply(m, true); }
    else if (mod && k === "r") { e.preventDefault(); if (m) app.reply(m); }
    else if (mod && e.shiftKey && k === "f") { e.preventDefault(); if (m) app.forward(m); }
    else if (mod && k === "f") { e.preventDefault(); searchInput?.focus(); }
    else if (mod && k === "j") { e.preventDefault(); app.aiOpen = !app.aiOpen; }
    else if (mod && k === "p") { e.preventDefault(); if (many) app.exportPdf(picked); else if (m) app.exportPdf([m]); }
    else if (mod && k === ",") { e.preventDefault(); app.settingsOpen = true; }
    else if (typing(e)) return;
    else if (mod && k === "a") { e.preventDefault(); app.pickAll(); }
    else if (mod) return;
    else if (k === "escape" && app.picked.length) { e.preventDefault(); app.clearPicked(); }
    else if (e.shiftKey && (k === "arrowdown" || k === "j")) { e.preventDefault(); app.pickStep(1); }
    else if (e.shiftKey && (k === "arrowup" || k === "k")) { e.preventDefault(); app.pickStep(-1); }
    else if (k === "arrowdown" || k === "j") { e.preventDefault(); app.clearPicked(); app.selectRelative(1); }
    else if (k === "arrowup" || k === "k") { e.preventDefault(); app.clearPicked(); app.selectRelative(-1); }
    else if (many && (k === "delete" || k === "backspace")) { e.preventDefault(); app.pickedMoveTo("trash"); }
    else if (many && k === "e") app.pickedMoveTo("archive");
    else if (many && k === "u") app.pickedFlag("seen", picked.some((x) => !x.seen));
    else if (many && k === "l") app.pickedFlag("flagged", picked.some((x) => !x.flagged));
    else if ((k === "delete" || k === "backspace") && m) { e.preventDefault(); app.moveTo(m, "trash"); }
    else if (k === "e" && m) app.moveTo(m, "archive");
    else if (k === "u" && m) app.toggleSeen(m);
    else if (k === "l" && m) app.toggleFlag(m);
  }

  function onCalendarKey(e: KeyboardEvent, mod: boolean, k: string) {
    const sel = cal.selected?.ev;
    if (mod && k === "n") { e.preventDefault(); cal.newEvent(); }
    else if (mod && k === ",") { e.preventDefault(); app.settingsOpen = true; }
    else if (mod && k === "r") { e.preventDefault(); cal.load(true); }
    else if (mod || typing(e)) return;
    else if (k === "escape") cal.selected = null;
    else if (k === "arrowleft") { e.preventDefault(); cal.go(-1); }
    else if (k === "arrowright") { e.preventDefault(); cal.go(1); }
    else if (k === "t") cal.today();
    // first letter of the view's name, in English and in Italian
    else if (k === "d" || k === "g") cal.setView("day");
    else if (k === "w" || k === "s") cal.setView("week");
    else if (k === "m") cal.setView("month");
    else if (k === "enter" && sel && !cal.calendar(sel.calendar)?.readOnly) cal.edit(sel);
    else if ((k === "delete" || k === "backspace") && sel && !sel.recurring && !cal.calendar(sel.calendar)?.readOnly) {
      e.preventDefault();
      cal.remove(sel, false);
    }
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="window">
  <div class="sidebar" class:mini={app.sidebar.mini}><Sidebar /></div>
  {#if app.mode === "calendar"}
    <div class="reader mode-view"><CalendarView /></div>
  {:else}
    <div class="list mode-view"><MessageList bind:searchInput /></div>
    <div class="reader mode-view"><Reader /></div>
    {#if app.aiOpen}<AiPanel />{/if}
  {/if}
</div>

{#if app.draft}<Composer />{/if}
{#if app.settingsOpen}<Settings />{/if}
{#if app.pendingLink}<LinkConfirm />{/if}
{#if cal.editing}<EventEditor />{/if}

{#if app.update}
  <div class="update" role="status">
    <div class="update-text">
      <b>{t("Yatagarasu {0} is available", app.update.version)}</b>
      <span>{t("You have version {0}.", app.update.current)}</span>
      {#if app.update.notes}<span class="notes">{app.update.notes}</span>{/if}
    </div>
    <button class="btn primary" disabled={app.updating} onclick={() => app.installUpdate()}>
      {app.updating ? t("Updating…") : t("Update and restart")}
    </button>
    <button class="btn" disabled={app.updating} onclick={() => (app.update = null)}>{t("Later")}</button>
  </div>
{/if}

{#if app.toast}
  <div class="toast" class:error={app.toast.kind === "error"} role="status">{app.toast.text}</div>
{/if}

<style>
  .window {
    display: flex;
    height: 100vh;
    width: 100vw;
  }
  .sidebar {
    width: 220px;
    flex-shrink: 0;
    overflow: hidden;
    transition: width 0.18s ease;
  }
  /* two classes: wins over the narrow-window width below */
  .sidebar.mini {
    width: 52px;
  }
  .list {
    width: 360px;
    flex-shrink: 0;
  }
  .reader {
    flex: 1;
    min-width: 0;
  }
  @media (max-width: 1100px) {
    .sidebar { width: 190px; }
    .list { width: 300px; }
  }
  .toast {
    position: fixed;
    bottom: 20px;
    left: 50%;
    transform: translateX(-50%);
    max-width: min(640px, 80vw);
    padding: 9px 16px;
    border-radius: 10px;
    background: rgba(40, 40, 42, 0.92);
    color: #fff;
    font-size: 12.5px;
    font-weight: 500;
    box-shadow: 0 8px 30px rgba(0, 0, 0, 0.25);
    z-index: 100;
    white-space: pre-wrap;
    animation: up 0.2s ease-out;
  }
  .toast.error {
    background: rgba(200, 40, 35, 0.94);
  }
  .update {
    position: fixed;
    right: 18px;
    bottom: 18px;
    width: min(380px, calc(100vw - 36px));
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    justify-content: flex-end;
    padding: 12px 14px;
    border-radius: 12px;
    background: var(--bg-elevated);
    box-shadow: var(--shadow-sheet);
    z-index: 90;
  }
  .update-text {
    flex: 1 0 100%;
    display: flex;
    flex-direction: column;
    gap: 3px;
    font-size: 12.5px;
  }
  .update-text span {
    color: var(--text-2);
    font-size: 12px;
  }
  .update-text .notes {
    white-space: pre-line;
    max-height: 7.5em;
    overflow-y: auto;
  }
  @keyframes up {
    from { opacity: 0; transform: translate(-50%, 8px); }
  }
</style>
