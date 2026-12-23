<script lang="ts">
  import "#lib/fonts.css";
  import "./app.css";
  import { onMount, untrack } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { app } from "#lib/state.svelte.js";
  import { errorText, type AttachmentRef } from "#lib/api.js";
  import Rail from "#lib/components/Rail.svelte";
  import Sidebar from "#lib/components/Sidebar.svelte";
  import MessageList from "#lib/components/MessageList.svelte";
  import Reader from "#lib/components/Reader.svelte";
  import AiPanel from "#lib/components/AiPanel.svelte";
  import Composer from "#lib/components/Composer.svelte";
  import Settings from "#lib/components/Settings.svelte";
  import LinkConfirm from "#lib/components/LinkConfirm.svelte";
  import CalendarView from "#lib/components/CalendarView.svelte";
  import EventEditor from "#lib/components/EventEditor.svelte";
  import CommandPalette from "#lib/components/CommandPalette.svelte";
  import Confirm from "#lib/components/Confirm.svelte";
  import Icon from "#lib/components/Icon.svelte";
  import { cal } from "#lib/calendar.svelte.js";
  import { offButtons } from "#lib/dialog.js";
  import { press, watchKeys } from "#lib/keys.js";
  import { t } from "#lib/i18n/index.js";
  import { roomFor } from "#lib/zoom.js";
  import { parseTarget, type Target } from "#lib/tray.js";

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

  // the size of the window itself: innerWidth changes with the zoom
  onMount(() => {
    const measure = async () => {
      const w = getCurrentWindow();
      const [size, scale] = await Promise.all([w.innerSize(), w.scaleFactor()]);
      app.zoomRoom = roomFor(size.width / scale, size.height / scale);
    };
    const onResize = () => measure().catch((e) => app.logError(String(e)));
    onResize();
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  });
  $effect(() => {
    getCurrentWebview().setZoom(app.zoomNow).catch((e) => app.logError(String(e)));
  });

  onMount(watchKeys);
  onMount(() => {
    // the window may have been opened to show something
    const asked = (window as { __YATA_SHOW__?: unknown }).__YATA_SHOW__;
    app.init(() => show(asked)).catch((e) => app.notify(String(e), "error"));
    // links clicked in emails: they arrive from on_new_window (Rust)
    const unlisten = [
      listen<string>("mail://open-link", (e) => app.requestOpenLink(e.payload)),
      // new or changed mail (IMAP IDLE, on the Rust side)
      listen<{ account: string }>("mail://changed", (e) => app.onServerChange(e.payload.account)),
      // IDLE connected or dropped: decides how much the periodic check is needed
      listen<{ account: string; ok: boolean }>("mail://idle", (e) => app.onIdleHealth(e.payload.account, e.payload.ok)),
      // from the tray and the notifications, with the window already open
      listen<string>("app://show", (e) => show(e.payload)),
      listen("app://quit", () => app.quit(true, writing).catch((e) => app.notify(errorText(e), "error"))),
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

  /** something typed that closing could lose */
  let writing = $derived(!!(app.draft || cal.editing || app.leaving?.state === "failed"));
  /** A clicked message, waiting for the window over the app to close. */
  let waiting = $state<Target | null>(null);
  /** What is open over the app stays: a message being written is not left for another place. */
  function show(asked: unknown) {
    const target = parseTarget(asked);
    if (!target) return;
    if (covered && target.to !== "refresh") waiting = target.to === "mail" ? target : waiting;
    else open(target);
  }
  const open = (target: Target) => void app.show(target).catch((e) => app.notify(errorText(e), "error"));
  $effect(() => {
    if (!waiting || covered) return;
    const target = waiting;
    waiting = null;
    untrack(() => open(target));
  });

  /** a window is open over the app */
  let covered = $derived(!!(app.draft || app.settingsOpen || app.pendingLink || cal.editing || app.paletteOpen || app.question));

  /** Ctrl with +, - and 0: the size, also with a window open. "=" is the key of "+" on many keyboards. */
  const zoomKey = (key: string) => (key === "+" || key === "=" ? 1 : key === "-" ? -1 : key === "0" ? 0 : null);

  function onKey(e: KeyboardEvent) {
    const zoom = press(e) === "command" ? zoomKey(e.key) : null;
    if (zoom !== null) {
      e.preventDefault();
      return app.setZoom(zoom);
    }
    // closes the window, as its button does: the background mail goes on, if it is enabled
    if (press(e) === "command" && !e.shiftKey && e.key.toLowerCase() === "q") {
      e.preventDefault();
      return void app.quit(false, writing).catch((err) => app.notify(errorText(err), "error"));
    }
    // the window in front has its own keys; and so has a control that used this one
    if (e.defaultPrevented || covered) return;
    // Alt, Super and what is pressed with them belong to the window manager
    const how = press(e);
    if (!how) return;
    const mod = how === "command";
    const k = e.key.toLowerCase();
    if (!mod && k.length === 1 && k !== " " && !app.letters) return;
    if (k === "f5") {
      e.preventDefault();
      if (!e.repeat) app.mode === "calendar" ? cal.load(true) : app.refreshAll();
      return;
    }
    if (mod && k === "k") { e.preventDefault(); app.openPalette(); return; }
    if (mod && k === "b") { e.preventDefault(); app.toggleSidebar(); return; }
    if (mod && k === "1") { e.preventDefault(); app.setMode("mail"); return; }
    if (mod && k === "2") { e.preventDefault(); app.setMode("calendar"); return; }
    if (app.mode === "calendar") return onCalendarKey(e, mod, k);
    // with a multi-selection the open message is hidden: no reply/forward,
    // and Delete, E, U and L act on all the selected messages. Otherwise they act
    // on the selected message, even if the reader is still loading it.
    const many = app.multi;
    const m = app.target;
    const picked = app.pickedMessages;
    if (mod && k === "n") { e.preventDefault(); app.compose(); }
    else if (mod && e.shiftKey && k === "r") { e.preventDefault(); app.withFull(m, (x) => app.reply(x, app.repliesToAll(true))); }
    else if (mod && k === "r") { e.preventDefault(); app.withFull(m, (x) => app.reply(x, app.repliesToAll(false))); }
    else if (mod && e.shiftKey && k === "f") { e.preventDefault(); app.withFull(m, (x) => app.forward(x)); }
    else if (mod && k === "f") { e.preventDefault(); app.focusSearch(); }
    else if (mod && k === "j") { e.preventDefault(); app.aiOpen = !app.aiOpen; }
    else if (mod && k === "p") { e.preventDefault(); if (many) app.exportPdf(picked); else if (m) app.exportPdf([m]); }
    else if (mod && k === ",") { e.preventDefault(); app.settingsOpen = true; }
    else if (typing(e)) return;
    else if (mod && k === "z" && app.toast?.undo) { e.preventDefault(); app.toast.undo(); }
    else if (mod && k === "z" && app.leaving) { e.preventDefault(); app.takeBack(); }
    else if (mod && k === "a") { e.preventDefault(); app.pickAll(); }
    else if (mod) return;
    else if (k === "escape" && app.picked.length) { e.preventDefault(); app.clearPicked(); }
    // reads on, from the row of the open message too; on any other button Space is the button's
    else if (k === " " && app.message && !many && !(e.target as Element).closest("button:not([aria-selected='true']), a")) { e.preventDefault(); app.scrollMessage(e.shiftKey ? -1 : 1); }
    else if (e.shiftKey && (k === "arrowdown" || k === "j")) { e.preventDefault(); app.pickStep(1); }
    else if (e.shiftKey && (k === "arrowup" || k === "k")) { e.preventDefault(); app.pickStep(-1); }
    else if (k === "home" || k === "end") {
      const list = app.visibleMessages;
      const to = k === "home" ? list[0] : list[list.length - 1];
      if (to) { e.preventDefault(); app.clearPicked(); app.select(to); }
    }
    else if (k === "arrowdown" || k === "j") { e.preventDefault(); app.clearPicked(); app.selectRelative(1); }
    else if (k === "arrowup" || k === "k") { e.preventDefault(); app.clearPicked(); app.selectRelative(-1); }
    else if (many && (k === "delete" || k === "backspace")) { e.preventDefault(); app.pickedMoveTo("trash"); }
    else if (many && k === "e") app.pickedMoveTo("archive");
    else if (many && k === "u") app.pickedFlag("seen", picked.some((x) => !x.seen));
    else if (many && k === "l") app.pickedFlag("flagged", picked.some((x) => !x.flagged));
    else if ((k === "delete" || k === "backspace") && m) { e.preventDefault(); app.moveTo(m, "trash"); }
    else if (k === "e" && m) app.moveTo(m, "archive");
    else if (k === "v" && m) { e.preventDefault(); app.openPalette("move"); }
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
    // on a button Enter is the button's. preventDefault, or this same key press
    // would also submit the form that opens, saving the event before it is seen
    else if (k === "enter" && sel && cal.canEdit(sel) && !(e.target as Element).closest("button, a")) {
      e.preventDefault();
      cal.edit(sel);
    } else if ((k === "delete" || k === "backspace") && sel && cal.canEdit(sel)) {
      e.preventDefault();
      if (sel.recurring) cal.choosing = true;
      else cal.askRemove(sel);
    }
  }
</script>

<svelte:window onkeydown={onKey} bind:innerWidth={app.width} />

<!-- the rail on the window ground, then the panes as rounded "islands" -->
<div class="window" class:with-ai={app.aiOpen}>
  <Rail />
  {#if app.sidebarShown}<div class="sidebar"><Sidebar /></div>{/if}
  {#if app.mode === "calendar"}
    <main class="island reader mode-view"><CalendarView /></main>
  {:else}
    <!-- hidden, not removed: it keeps its place in the list -->
    <div class="island list mode-view" class:away={!app.listShown}><MessageList /></div>
    <main class="island reader mode-view"><Reader /></main>
    {#if app.aiOpen}<AiPanel />{/if}
  {/if}
</div>

{#if app.draft}<Composer />{/if}
{#if app.settingsOpen}<Settings />{/if}
{#if app.pendingLink}<LinkConfirm />{/if}
{#if cal.editing}<EventEditor />{/if}
{#if app.paletteOpen}<CommandPalette />{/if}

<!-- not over a window: it would cover its buttons, out of reach of the keyboard. In the settings it is in their page -->
{#if app.update && !covered}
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

{#if app.question}{#key app.question}<Confirm />{/key}{/if}

<!-- a sent message that can still be taken back. The seconds are not read out one by one -->
{#if app.leaving && !app.draft}
  {@const l = app.leaving}
  <div class="toast leaving" class:above={app.toast} class:error={l.state === "failed"} use:offButtons role="status">
    {#if l.state === "waiting"}
      <span>{t("Message on its way")}</span>
      <span class="left" aria-hidden="true">{t("{0} s", l.left)}</span>
      <button class="undo" title="Ctrl+Z" onclick={() => app.takeBack()}>{t("Undo")}</button>
      <button class="undo" onclick={() => app.sendNow()}>{t("Send now")}</button>
    {:else if l.state === "sending"}
      <div class="spinner"></div><span>{t("Sending…")}</span>
    {:else}
      <span>{t("Message not sent")}</span>
      <button class="undo" onclick={() => app.takeBack()}>{t("Open it")}</button>
    {/if}
  </div>
{/if}

<!-- both regions are always there: a screen reader reads what appears inside them -->
{#each ["status", "alert"] as const as role (role)}
  <div {role} aria-live={role === "alert" ? "assertive" : "polite"}>
    {#if app.toast && (app.toast.kind === "error") === (role === "alert")}
      <!-- stays while the pointer or the focus is on it: errors can be long -->
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div
        use:offButtons
        class="toast"
        class:error={role === "alert"}
        onpointerenter={() => app.holdToast(true)}
        onpointerleave={() => app.holdToast(false)}
        onfocusin={() => app.holdToast(true)}
        onfocusout={() => app.holdToast(false)}
      >
        <span>{app.toast.text}</span>
        {#if app.toast.undo}<button class="undo" title="Ctrl+Z" onclick={app.toast.undo}>{t("Undo")}</button>{/if}
        <button class="x" aria-label={t("Close")} onclick={() => (app.toast = null)}><Icon name="close" size={13} /></button>
      </div>
    {/if}
  </div>
{/each}

<style>
  .window {
    display: flex;
    gap: 6px;
    height: 100vh;
    width: 100vw;
    padding: 6px 6px 6px 0;
    background: var(--chrome);
  }
  .sidebar {
    width: 232px;
    flex-shrink: 0;
  }
  .island {
    border-radius: 12px;
    background: var(--island);
    overflow: hidden;
  }
  .list {
    width: 440px;
    flex-shrink: 0;
  }
  .reader {
    flex: 1;
    min-width: 0;
  }
  .away {
    display: none;
  }
  /* Room for the message, down to the smallest window (940 px). With the
     assistant open it never has less than 480 px: the sidebar (under 1520),
     then the list (under 1200), make way: app.sidebarShown and app.listShown. */
  @media (max-width: 1659px) {
    .with-ai .list { width: 340px; }
  }
  @media (max-width: 1279px) {
    .with-ai .list { width: 300px; }
  }
  @media (max-width: 1200px) {
    .sidebar { width: 208px; }
    .list { width: 360px; }
  }
  @media (max-width: 1040px) {
    .sidebar { width: 188px; }
    .list { width: 300px; }
  }
  /* a floating layer: raised surface, 16 px corners; errors keep the danger colour */
  .toast {
    position: fixed;
    bottom: 22px;
    left: 50%;
    transform: translateX(-50%);
    max-width: min(640px, 80vw);
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 11px 10px 11px 16px;
    border-radius: 16px;
    background: var(--raised);
    color: var(--text);
    font-size: 13px;
    font-weight: 500;
    box-shadow: var(--shadow-sheet);
    z-index: 100;
    white-space: pre-wrap;
    animation: toast var(--motion-slow) var(--ease-enter) backwards;
  }
  .leaving {
    align-items: center;
    padding-right: 12px;
  }
  .leaving .left {
    min-width: 2.4em;
    color: var(--text-2);
    text-align: right;
  }
  /* a notice below it */
  .leaving.above {
    margin-bottom: 52px;
  }
  .toast span {
    max-height: 40vh;
    overflow-y: auto;
    overflow-wrap: anywhere;
    user-select: text;
    -webkit-user-select: text;
  }
  .toast button {
    flex: none;
    display: grid;
    place-items: center;
    min-width: 24px;
    height: 24px;
    margin: -3px 0;
    border-radius: 6px;
    color: inherit;
  }
  .toast .undo {
    padding: 0 8px;
    color: var(--accent-text);
    font-weight: 600;
  }
  .toast button:hover {
    background: color-mix(in oklch, currentColor 14%, transparent);
  }
  .toast.error {
    /* the soft tint is see-through in the dark theme: over an opaque ground */
    background: linear-gradient(var(--danger-soft), var(--danger-soft)) var(--raised);
    color: var(--danger);
    box-shadow: var(--shadow-sheet), inset 0 0 0 1px color-mix(in oklch, var(--danger) 45%, transparent);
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
    padding: 14px 16px;
    border-radius: 16px;
    background: var(--raised);
    box-shadow: var(--shadow-sheet);
    z-index: 90;
    animation: var(--enter-sheet);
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
  /* its own: it is centered with a transform */
  @keyframes toast {
    from { opacity: 0; transform: translate(-50%, 8px); }
  }
</style>
