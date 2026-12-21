<script lang="ts">
  // The rail: always visible, on the window ground. Mail and calendar at the
  // top, then the accounts as letters (a click limits the window to one
  // account), then the palette, refresh, settings and the sidebar toggle.
  import { app } from "#lib/state.svelte.js";
  import { cal } from "#lib/calendar.svelte.js";
  import { t } from "#lib/i18n/index.js";
  import Icon from "./Icon.svelte";

  let accounts = $derived(app.accounts.filter((a) => a.hasSecret));
  let multi = $derived(accounts.length > 1);

  /** The account's own colour if the user chose one, else one of the six account marks. */
  function color(id: string, i: number) {
    return app.colors[id] ?? `var(--acct-${(i % 6) + 1})`;
  }
  /** Text on a colour the user chose: dark on light colours, white on dark ones. */
  function ink(id: string) {
    const c = app.colors[id];
    if (!c) return "var(--acct-ink)";
    const n = parseInt(c.slice(1, 7), 16);
    const lum = (0.2126 * ((n >> 16) & 255) + 0.7152 * ((n >> 8) & 255) + 0.0722 * (n & 255)) / 255;
    return lum > 0.6 ? "#111" : "#fff";
  }
  function unread(id: string) {
    return app.roleFolder(id, "inbox")?.unread ?? 0;
  }
</script>

<nav class="rail" aria-label={t("Apps and accounts")}>
  <button class="app" class:on={app.mode === "mail"} aria-label={t("Mail")} aria-current={app.mode === "mail" ? "page" : undefined} title={t("Mail (Ctrl+1)")} onclick={() => app.setMode("mail")}>
    <Icon name="envelope" size={18} />
    {#if app.mode !== "mail" && app.unreadInbox > 0}<span class="dot" aria-hidden="true"></span>{/if}
  </button>
  <button class="app" class:on={app.mode === "calendar"} aria-label={t("Calendar")} aria-current={app.mode === "calendar" ? "page" : undefined} title={t("Calendar (Ctrl+2)")} onclick={() => app.setMode("calendar")}>
    <Icon name="calendar" size={18} />
  </button>

  {#if accounts.length}
    <span class="sep"></span>
    {#if multi}
      <button class="all" class:on={!app.scope} aria-pressed={!app.scope} aria-label={t("All accounts")} title={t("All accounts")} onclick={() => app.setScope(null)}>
        <Icon name="layers" size={16} />
      </button>
    {/if}
    {#each accounts as a, i (a.id)}
      <button
        class="acct"
        class:on={app.scope === a.id || !multi}
        aria-pressed={app.scope === a.id}
        aria-label={a.name || a.email}
        title={multi ? t("Only {0} — {1}", a.name || a.email, a.email) : a.email}
        style:--c={color(a.id, i)}
        style:color={ink(a.id)}
        onclick={() => multi && app.setScope(app.scope === a.id ? null : a.id)}
      >
        {(a.name || a.email).trim().charAt(0).toUpperCase()}
        {#if app.scope !== a.id && unread(a.id) > 0}<span class="dot" aria-hidden="true"></span>{/if}
      </button>
    {/each}
  {/if}

  <span class="spacer"></span>
  <button class="tool" aria-label={t("Command palette")} title={t("Command palette (Ctrl+K)")} onclick={() => app.openPalette()}>
    <Icon name="search" size={17} />
  </button>
  <button class="tool" aria-label={t("Refresh")} title={t("Refresh")} onclick={() => (app.mode === "calendar" ? cal.load(true) : app.refreshAll())}>
    <Icon name="refresh" size={17} />
  </button>
  <button class="tool" aria-label={t("Settings")} title={t("Settings (Ctrl+,)")} onclick={() => (app.settingsOpen = true)}>
    <Icon name="gear" size={17} />
  </button>
  <button
    class="tool"
    aria-label={app.sidebar.mini ? t("Show sidebar") : t("Hide sidebar")}
    aria-expanded={!app.sidebar.mini}
    title={app.sidebar.mini ? t("Show sidebar (Ctrl+B)") : t("Hide sidebar (Ctrl+B)")}
    onclick={() => app.toggleSidebar()}
  >
    <Icon name="sidebar" size={17} />
  </button>
</nav>

<style>
  .rail {
    width: 52px;
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    padding: 2px 0 4px;
  }
  .app {
    position: relative;
    display: grid;
    place-items: center;
    width: 38px;
    height: 38px;
    border-radius: 8px;
    color: var(--text-2);
    transition: background 0.12s, color 0.12s;
  }
  .app:hover {
    background: var(--chrome-hover);
    color: var(--text);
  }
  .app.on {
    background: var(--chrome-selected);
    color: var(--text);
  }
  .sep {
    width: 22px;
    height: 1px;
    margin: 6px 0;
    background: var(--separator);
  }
  .all {
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    border-radius: 50%;
    color: var(--text-2);
    transition: box-shadow 0.12s, color 0.12s;
  }
  .all:hover {
    color: var(--text);
  }
  .all.on {
    color: var(--text);
    box-shadow: 0 0 0 2px var(--text);
  }
  .acct {
    position: relative;
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    margin: 2px 0;
    border-radius: 50%;
    background: var(--c);
    font-size: 12px;
    font-weight: 600;
    transition: box-shadow 0.12s, opacity 0.12s;
  }
  .acct:hover {
    box-shadow: 0 0 0 2px var(--chrome), 0 0 0 3.5px var(--c);
  }
  .acct.on {
    box-shadow: 0 0 0 2px var(--chrome), 0 0 0 4px var(--text);
  }
  .dot {
    position: absolute;
    top: 1px;
    right: 1px;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--accent);
    box-shadow: 0 0 0 2px var(--chrome);
  }
  .app .dot {
    top: 7px;
    right: 7px;
  }
  .spacer {
    flex: 1;
  }
  .tool {
    display: grid;
    place-items: center;
    width: 34px;
    height: 30px;
    border-radius: 8px;
    color: var(--text-2);
    transition: background 0.12s, color 0.12s;
  }
  .tool:hover {
    background: var(--chrome-hover);
    color: var(--text);
  }
</style>
