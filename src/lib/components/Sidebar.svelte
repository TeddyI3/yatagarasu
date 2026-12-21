<script lang="ts">
  import { app, roleTitle } from "#lib/state.svelte.js";
  import Icon from "./Icon.svelte";
  import { folderTree } from "#lib/folders.js";
  import { cal } from "#lib/calendar.svelte.js";
  import { t } from "#lib/i18n/index.js";
  import { PALETTE } from "#lib/colors.js";
  import ContextMenu, { type MenuItem } from "./ContextMenu.svelte";

  /** icon per role (where the role name is not already an icon) */
  const roleIcon: Record<string, string> = { flagged: "flag" };

  let multi = $derived(app.accounts.filter((a) => a.hasSecret).length > 1);
  let collapsed = $state<Record<string, boolean>>({});

  function active(account: string, path: string) {
    return app.view.kind === "folder" && app.view.account === account && app.view.path === path;
  }

  // default AI provider, shown only if the user chose it (issue #4)
  const aiName = $derived(
    app.config?.aiAuto ? null : app.config?.providers.find((p) => p.id === app.config?.defaultProvider)?.name ?? null,
  );

  // ---------- right-click menu: mark as read, colors ----------
  let menu = $state<{ x: number; y: number; items: MenuItem[] } | null>(null);
  let colorInput = $state<HTMLInputElement>();
  let colorKey = "";

  function colorItems(key: string): MenuItem[] {
    const current = app.colors[key] ?? null;
    return [
      ...PALETTE.map((c): MenuItem => ({ label: c.label, color: c.value, checked: current === c.value, action: () => app.setColor(key, c.value) })),
      "sep",
      {
        label: t("Custom…"),
        color: current && !PALETTE.some((c) => c.value === current) ? current : undefined,
        action: () => {
          colorKey = key;
          if (colorInput) {
            colorInput.value = current ?? "#007aff";
            colorInput.click();
          }
        },
      },
      { label: t("No color"), disabled: !current, action: () => app.setColor(key, null) },
    ];
  }

  function folderMenu(e: MouseEvent, account: string, path: string) {
    e.preventDefault();
    menu = {
      x: e.clientX,
      y: e.clientY,
      items: [
        { label: t("Open"), icon: "folder", action: () => app.openView({ kind: "folder", account, path }) },
        { label: t("Mark all as read"), icon: "envelopeOpen", action: () => app.markFolderRead(account, path) },
        "sep",
        { label: t("Folder color"), icon: "palette", items: colorItems(`${account}\u0000${path}`) },
      ],
    };
  }

  function accountMenu(e: MouseEvent, account: string) {
    e.preventDefault();
    menu = { x: e.clientX, y: e.clientY, items: [{ label: t("Account color"), icon: "palette", items: colorItems(account) }] };
  }
</script>

<aside class="sidebar">
  <div class="top">
    <span class="brand"><img src="/favicon.png" alt="" /> Yatagarasu</span>
    <div class="spacer"></div>
    <button
      class="tb-btn"
      title={t("Refresh")}
      aria-label={t("Refresh")}
      onclick={() => (app.mode === "calendar" ? cal.load(true) : app.refreshAll())}
    >
      <Icon name="refresh" size={16} />
    </button>
  </div>

  <div class="modes" role="tablist">
    <button role="tab" aria-selected={app.mode === "mail"} class:on={app.mode === "mail"} title={t("Mail (Ctrl+1)")} onclick={() => app.setMode("mail")}>
      <Icon name="envelope" size={14} /> {t("Mail")}
      {#if app.unreadInbox > 0 && app.mode !== "mail"}<span class="pill">{app.unreadInbox}</span>{/if}
    </button>
    <button role="tab" aria-selected={app.mode === "calendar"} class:on={app.mode === "calendar"} title={t("Calendar (Ctrl+2)")} onclick={() => app.setMode("calendar")}>
      <Icon name="calendar" size={14} /> {t("Calendar")}
    </button>
  </div>

  {#if app.mode === "calendar"}
    <nav>
      {#each app.accounts.filter((a) => a.hasSecret) as acc (acc.id)}
        {@const list = cal.calendars.filter((c) => c.account === acc.id)}
        {@const err = cal.errors.find((e) => e.account === acc.id)}
        {#if list.length || err}
          <div class="section" title={acc.email}>{acc.name || acc.email}</div>
          {#each list as c (c.url)}
            <button class="row cal-row" onclick={() => cal.toggle(c.url)} title={c.readOnly ? t("{0} (read-only)", c.name) : c.name}>
              <span class="box" class:off={cal.hidden[c.url]} style:--c={cal.colorOf(c.url)}>
                {#if !cal.hidden[c.url]}<Icon name="check" size={11} stroke={2.4} />{/if}
              </span>
              <span class="label">{c.name}</span>
              {#if c.readOnly}<span class="ro" title={t("Read-only")}><Icon name="lock" size={12} /></span>{/if}
            </button>
          {/each}
          {#if err}<div class="cal-error" title={err.message}>{err.message}</div>{/if}
        {/if}
      {/each}
      {#if !cal.calendars.length && !cal.errors.length}
        <div class="empty"><div class="spinner"></div></div>
      {/if}
    </nav>
  {:else}
  <nav>
    {#if multi}
      <div class="section">{t("Mailboxes")}</div>
      <button class="row" class:active={app.view.kind === "unified"} onclick={() => app.openView({ kind: "unified" })}>
        <span class="ico"><Icon name="inbox" size={17} /></span>
        <span class="label">{t("All Inboxes")}</span>
        {#if app.unreadInbox > 0}<span class="badge">{app.unreadInbox}</span>{/if}
      </button>
    {/if}

    {#each app.accounts.filter((a) => a.hasSecret) as acc (acc.id)}
      {@const fs = app.folders[acc.id] ?? []}
      {@const tree = folderTree(fs)}
      {@const favorites = tree.favorites}
      {@const others = tree.others}
      {#if multi}
        <button class="section toggle" title={acc.email} onclick={() => (collapsed[acc.id] = !collapsed[acc.id])} oncontextmenu={(e) => accountMenu(e, acc.id)}>
          <span class="chev" class:closed={collapsed[acc.id]}><Icon name="chevronDown" size={11} /></span>
          {#if app.colors[acc.id]}<span class="acc-dot" style:background={app.colors[acc.id]}></span>{/if}
          {acc.name || acc.email}
        </button>
      {:else if favorites.length}
        <div class="section">{t("Favorites")}</div>
      {/if}
      {#if !collapsed[acc.id]}
        {#each favorites as { f, depth } (f.path)}
          {#if f.role}
            {@render row(acc.id, f.path, roleTitle[f.role] ?? f.name, roleIcon[f.role] ?? f.role, f.unread, depth)}
          {:else}
            {@render row(acc.id, f.path, f.name, "folder", f.unread, depth)}
          {/if}
        {/each}
        {#if others.length}
          {#if !multi}<div class="section" title={acc.email}>{acc.email}</div>{/if}
          {#each others as { f, depth } (f.path)}
            {@render row(acc.id, f.path, f.name, "folder", f.unread, depth)}
          {/each}
        {/if}
        {#if !fs.length}
          <div class="empty"><div class="spinner"></div></div>
        {/if}
      {/if}
    {/each}
  </nav>
  {/if}

  <div class="bottom">
    <button class="tb-btn" title={t("Settings (Ctrl+,)")} aria-label={t("Settings")} onclick={() => (app.settingsOpen = true)}>
      <Icon name="gear" size={17} />
    </button>
    {#if aiName}
      <button class="provider" title={t("Default AI provider")} onclick={() => { app.settingsTab = "ai"; app.settingsOpen = true; }}>
        <Icon name="sparkles" size={13} />
        {aiName}
      </button>
    {/if}
  </div>
</aside>

{#if menu}
  <ContextMenu x={menu.x} y={menu.y} items={menu.items} onclose={() => (menu = null)} />
{/if}
<!-- native color picker for "Custom…" (opened from the menu) -->
<input
  class="color-input"
  type="color"
  tabindex="-1"
  aria-hidden="true"
  bind:this={colorInput}
  oninput={(e) => app.setColor(colorKey, e.currentTarget.value)}
/>

{#snippet row(account: string, path: string, label: string, icon: string, unread: number, depth: number)}
  <button
    class="row"
    class:active={active(account, path)}
    style:padding-left="{10 + depth * 14}px"
    onclick={() => app.openView({ kind: "folder", account, path })}
    oncontextmenu={(e) => folderMenu(e, account, path)}
  >
    <span class="ico" style:color={app.colorOf(account, path)}><Icon name={icon} size={17} /></span>
    <span class="label">{label}</span>
    {#if unread > 0}<span class="badge">{unread}</span>{/if}
  </button>
{/snippet}

<style>
  .sidebar {
    display: flex;
    flex-direction: column;
    height: 100%;
    background: var(--bg-sidebar);
    border-right: 0.5px solid var(--separator);
  }
  .top {
    height: 52px;
    display: flex;
    align-items: center;
    padding: 0 10px 0 16px;
    flex-shrink: 0;
  }
  .brand {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-weight: 700;
    font-size: 13px;
    letter-spacing: -0.01em;
  }
  .brand img {
    width: 22px;
    height: 22px;
  }
  .spacer {
    flex: 1;
    align-self: stretch;
  }
  .modes {
    display: flex;
    margin: 0 10px 6px;
    padding: 2px;
    border-radius: 8px;
    background: var(--bg-input);
  }
  .modes button {
    flex: 1;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    height: 24px;
    border-radius: 6px;
    font-size: 12px;
    font-weight: 500;
    color: var(--text-2);
  }
  .modes button.on {
    background: var(--bg-elevated);
    color: var(--text);
    box-shadow: 0 1px 2px rgba(0, 0, 0, 0.12), 0 0 0 0.5px var(--separator);
  }
  .pill {
    font-size: 10.5px;
    padding: 0 5px;
    border-radius: 8px;
    background: var(--accent);
    color: #fff;
    font-variant-numeric: tabular-nums;
  }
  .cal-row .box {
    width: 15px;
    height: 15px;
    border-radius: 4px;
    margin: 0 2px 0 1px;
    display: grid;
    place-items: center;
    background: var(--c);
    color: #fff;
    border: 1.5px solid var(--c);
    flex-shrink: 0;
  }
  .cal-row .box.off {
    background: transparent;
  }
  .ro {
    display: flex;
    color: var(--text-3);
  }
  .cal-error {
    font-size: 11px;
    color: var(--danger);
    padding: 2px 8px 6px;
    overflow: hidden;
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
  }
  nav {
    flex: 1;
    overflow-y: auto;
    padding: 0 10px 10px;
  }
  .section {
    font-size: 11px;
    font-weight: 600;
    color: var(--text-3);
    padding: 14px 8px 5px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .toggle {
    display: flex;
    align-items: center;
    gap: 4px;
    width: 100%;
    text-align: left;
  }
  .toggle:hover {
    color: var(--text-2);
  }
  .chev {
    display: inline-flex;
    transition: transform 0.15s;
  }
  .chev.closed {
    transform: rotate(-90deg);
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    height: 28px;
    padding-right: 8px;
    border-radius: 6px;
    text-align: left;
    color: var(--text);
    transition: background-color 0.12s;
  }
  .row:hover {
    background: var(--bg-hover);
  }
  .row.active {
    background: var(--bg-selected-muted);
  }
  .acc-dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    flex-shrink: 0;
  }
  .color-input {
    position: fixed;
    left: -100px;
    top: 0;
    width: 1px;
    height: 1px;
    opacity: 0;
  }
  .ico {
    color: var(--accent);
    display: flex;
  }
  .label {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .badge {
    font-size: 11.5px;
    font-weight: 500;
    color: var(--text-2);
    font-variant-numeric: tabular-nums;
  }
  .empty {
    display: grid;
    place-items: center;
    padding: 30px;
  }
  .bottom {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 8px 10px;
    border-top: 0.5px solid var(--separator);
  }
  .provider {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 11.5px;
    color: var(--text-2);
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    min-width: 0;
    padding: 2px 6px;
    border: none;
    border-radius: 5px;
    background: none;
    font: inherit;
    font-size: 11.5px;
    cursor: default;
  }
  .provider:hover {
    background: var(--bg-hover);
    color: var(--text);
  }
</style>
