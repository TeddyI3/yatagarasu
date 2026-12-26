<script lang="ts">
  // The sidebar pane: the scope's title, the primary action (Compose / New
  // event), then mailboxes and folders, or calendars. Hidden with Ctrl+B: the
  // rail stays.
  import { app, roleTitle } from "#lib/state.svelte.js";
  import Icon from "./Icon.svelte";
  import { folderTree } from "#lib/folders.js";
  import { cal } from "#lib/calendar.svelte.js";
  import { t, tn } from "#lib/i18n/index.js";
  import { PALETTE } from "#lib/colors.js";
  import { inkOn } from "#lib/ink.js";
  import ContextMenu, { type MenuItem } from "./ContextMenu.svelte";

  /** icon per role (where the role name is not already an icon) */
  const roleIcon: Record<string, string> = { flagged: "flag" };

  let accounts = $derived(app.accounts.filter((a) => a.hasSecret));
  let multi = $derived(accounts.length > 1);
  /** accounts listed in the pane: the scope's, or all */
  let shown = $derived(app.scope ? accounts.filter((a) => a.id === app.scope) : accounts);
  let scoped = $derived(shown.length === 1 ? shown[0] : null);
  const folded = (account: string) => multi && !app.scope && app.sidebar.folded.includes(account);

  let title = $derived(scoped ? scoped.name || scoped.email : t("All accounts"));
  let subtitle = $derived.by(() => {
    if (app.mode === "calendar") {
      const n = cal.calendars.filter((c) => !app.scope || c.account === app.scope).length;
      return tn("{0} calendar", "{0} calendars", n);
    }
    return scoped ? scoped.email : accounts.map((a) => a.name || a.email).join(", ");
  });

  function active(account: string, path: string) {
    return app.view.kind === "folder" && app.view.account === account && app.view.path === path;
  }

  // ---------- right-click menus: mark as read, colours ----------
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

  function accountUnread(id: string) {
    return app.roleFolder(id, "inbox")?.unread ?? 0;
  }
</script>

<aside class="sidebar" aria-label={app.mode === "calendar" ? t("Calendars") : t("Mailboxes")}>
  <header>
    {#if scoped && multi}<span class="scope-dot" style:background={app.markOf(scoped.id).color}></span>{/if}
    <div class="titles">
      <div class="title">{title}</div>
      <div class="subtitle" title={subtitle}>{subtitle}</div>
    </div>
  </header>

  {#if app.mode === "calendar"}
    <button class="primary" onclick={() => cal.newEvent()}>
      <Icon name="plus" size={15} />
      <span>{t("New event")}</span>
      <kbd class="on-primary">Ctrl N</kbd>
    </button>
    <nav>
      {#each shown as acc (acc.id)}
        {@const list = cal.calendars.filter((c) => c.account === acc.id)}
        {@const err = cal.errors.find((e) => e.account === acc.id)}
        {#if list.length || err}
          {#if !scoped}<div class="section" title={acc.email}>{acc.name || acc.email}</div>{/if}
          {#each list as c (c.url)}
            <button class="row" onclick={() => cal.toggle(c.url)} aria-pressed={!cal.hidden[c.url]} title={c.readOnly ? t("{0} (read-only)", c.name) : c.name}>
              <span class="box" class:off={cal.hidden[c.url]} style:--c={cal.colorOf(c.url)} style:--ink={inkOn(cal.colorOf(c.url))}>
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
        <div class="empty">{#if cal.listed}{t("No calendars")}{:else}<div class="spinner"></div>{/if}</div>
      {/if}
    </nav>
  {:else}
    <button class="primary" onclick={() => app.compose()} title={t("New message (Ctrl+N)")}>
      <Icon name="compose" size={15} />
      <span>{t("Compose")}</span>
      <kbd class="on-primary">Ctrl N</kbd>
    </button>
    <nav>
      {#if multi && !app.scope}
        <button class="row unified" class:active={app.view.kind === "unified"} aria-current={app.view.kind === "unified" ? "page" : undefined} onclick={() => app.openView({ kind: "unified" })}>
          <span class="ico"><Icon name="inbox" size={16} /></span>
          <span class="label">{t("All Inboxes")}</span>
          {#if app.unreadInbox > 0}{@render badge(app.unreadInbox)}{/if}
        </button>
      {/if}

      {#each shown as acc (acc.id)}
        {@const fs = app.folders[acc.id] ?? []}
        {@const tree = folderTree(fs)}
        {@const shut = folded(acc.id)}
        {#if multi && !app.scope}
          <button class="section toggle" title={acc.email} aria-expanded={!shut} onclick={() => app.toggleAccountFolded(acc.id)} oncontextmenu={(e) => accountMenu(e, acc.id)}>
            <span class="acc-dot" style:background={app.markOf(acc.id).color}></span>
            <span class="label">{acc.name || acc.email}</span>
            <span class="chev" class:closed={shut}><Icon name="chevronDown" size={11} /></span>
            {#if shut && accountUnread(acc.id) > 0}{@render badge(accountUnread(acc.id))}{/if}
          </button>
        {/if}
        <!-- kept in the page while folded, so it can slide; inert takes it out of the Tab order -->
        <div class="folders" class:shut inert={shut}>
          <div class="folders-inner">
            {#each tree.favorites as { f, depth } (f.path)}
              {#if f.role}
                {@render row(acc.id, f.path, roleTitle[f.role] ?? f.name, roleIcon[f.role] ?? f.role, f.unread, depth)}
              {:else}
                {@render row(acc.id, f.path, f.name, "folder", f.unread, depth)}
              {/if}
            {/each}
            {#if tree.others.length}
              {#if scoped}<div class="section sub">{t("Folders")}</div>{/if}
              {#each tree.others as { f, depth } (f.path)}
                {@render row(acc.id, f.path, f.name, "folder", f.unread, depth)}
              {/each}
            {/if}
            {#if !fs.length}
              {#if app.folderErrors[acc.id]}
                <div class="cal-error" title={app.folderErrors[acc.id]}>{t("Folders not loaded")}</div>
              {:else}
                <div class="empty"><div class="spinner"></div></div>
              {/if}
            {/if}
          </div>
        </div>
      {/each}
    </nav>
  {/if}
</aside>

{#if menu}
  <ContextMenu x={menu.x} y={menu.y} items={menu.items} onclose={() => (menu = null)} />
{/if}
<!-- native colour picker for "Custom…" (opened from the menu) -->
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
    aria-current={active(account, path) ? "page" : undefined}
    style:padding-left="{10 + depth * 14}px"
    onclick={() => app.openView({ kind: "folder", account, path })}
    oncontextmenu={(e) => folderMenu(e, account, path)}
  >
    <span class="ico" style:color={app.colorOf(account, path)}><Icon name={icon} size={16} /></span>
    <span class="label">{label}</span>
    {#if unread > 0}{@render badge(unread)}{/if}
  </button>
{/snippet}

{#snippet badge(n: number)}
  <span class="badge"><span aria-hidden="true">{n}</span><span class="sr-only">{t("{0} unread", n)}</span></span>
{/snippet}

<style>
  .sidebar {
    display: flex;
    flex-direction: column;
    gap: 2px;
    height: 100%;
    padding: 14px 8px 8px;
    border-radius: 12px;
    background: var(--island);
  }
  header {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 8px 10px;
    min-width: 0;
  }
  .scope-dot {
    flex: none;
    width: 10px;
    height: 10px;
    border-radius: 50%;
  }
  .titles {
    min-width: 0;
  }
  .title {
    font-size: 14px;
    line-height: 20px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .subtitle {
    font-size: 12px;
    line-height: 16px;
    color: var(--text-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .primary {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 32px;
    padding: 0 8px;
    margin-bottom: 8px;
    border-radius: 8px;
    background: var(--primary);
    color: var(--on-primary);
    font-weight: 500;
    flex-shrink: 0;
  }
  .primary:hover {
    filter: brightness(1.08);
  }
  .primary:active {
    background: color-mix(in oklch, var(--primary) 82%, var(--bg));
    filter: none;
  }
  .primary span {
    flex: 1;
    white-space: nowrap;
    text-align: left;
  }
  kbd.on-primary {
    padding: 0;
    white-space: nowrap;
    border: 0;
    color: inherit;
    opacity: 0.6;
  }
  nav {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }
  /* rows keep their height: the pane scrolls instead */
  nav > :global(*),
  .folders-inner > :global(*) {
    flex-shrink: 0;
  }
  .section {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 16px 10px 4px;
    font-size: 12px;
    line-height: 16px;
    font-weight: 500;
    color: var(--text-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .section.sub {
    padding-top: 12px;
  }
  .toggle {
    width: 100%;
    height: 30px;
    padding: 0 10px;
    margin-top: 10px;
    border-radius: 8px;
    color: var(--text);
    font-size: 13px;
    text-align: left;
  }
  .toggle:hover {
    background: var(--bg-hover);
  }
  .toggle .label {
    flex: none;
  }
  .acc-dot {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 50%;
  }
  .chev {
    display: inline-flex;
    color: var(--text-2);
    transition: transform var(--motion-normal) var(--ease-standard);
  }
  .chev.closed {
    transform: rotate(-90deg);
  }
  .toggle .badge {
    margin-left: auto;
  }
  /* folding an account: the list slides closed */
  .folders {
    display: grid;
    grid-template-rows: 1fr;
    transition: grid-template-rows var(--motion-normal) var(--ease-standard);
  }
  .folders.shut {
    grid-template-rows: 0fr;
  }
  .folders-inner {
    min-height: 0;
    overflow: hidden;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    height: 30px;
    padding-right: 10px;
    border-radius: 8px;
    text-align: left;
    color: var(--text);
    flex-shrink: 0;
    transition: background-color var(--motion-leave);
  }
  .row:hover {
    background: var(--bg-hover);
  }
  /* inside the row: the pane scrolls and folds, and would cut a ring around it */
  .row:focus-visible,
  .toggle:focus-visible {
    outline-offset: -2px;
  }
  .row.unified {
    padding-left: 10px;
  }
  .row.active {
    background: var(--bg-selected-muted);
    font-weight: 500;
  }
  .ico {
    display: flex;
    color: var(--text-2);
  }
  .label {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .badge {
    font-size: 12px;
    color: var(--text-2);
    font-variant-numeric: tabular-nums;
  }
  .box {
    width: 15px;
    height: 15px;
    margin-left: 10px;
    border-radius: 4px;
    display: grid;
    place-items: center;
    background: var(--c);
    color: var(--ink);
    border: 1.5px solid var(--c);
    flex-shrink: 0;
  }
  .box.off {
    background: transparent;
  }
  .ro {
    display: flex;
    color: var(--text-3);
  }
  .cal-error {
    font-size: 12px;
    color: var(--danger);
    padding: 2px 10px 6px;
    overflow: hidden;
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
  }
  .empty {
    display: grid;
    place-items: center;
    padding: 30px;
  }
  .color-input {
    position: fixed;
    left: -100px;
    top: 0;
    width: 1px;
    height: 1px;
    opacity: 0;
  }
</style>
