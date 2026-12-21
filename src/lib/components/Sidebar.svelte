<script lang="ts">
  import { app, roleTitle } from "#lib/state.svelte.js";
  import Icon from "./Icon.svelte";
  import { folderTree } from "#lib/folders.js";
  import { cal } from "#lib/calendar.svelte.js";
  import { t } from "#lib/i18n/index.js";
  import { PALETTE } from "#lib/colors.js";
  import ContextMenu, { type MenuItem } from "./ContextMenu.svelte";
  import { avatarColor, initials } from "#lib/format.js";
  import { shortCount } from "#lib/sidebar.js";

  /** icon per role (where the role name is not already an icon) */
  const roleIcon: Record<string, string> = { flagged: "flag" };

  let multi = $derived(app.accounts.filter((a) => a.hasSecret).length > 1);
  // icon-only mode and folded accounts: saved in app.sidebar (issue #7)
  const mini = $derived(app.sidebar.mini);
  const folded = (account: string) => app.sidebar.folded.includes(account);
  /** tooltip of an icon in icon-only mode: its name, and the unread count */
  const tip = (label: string, unread: number) => (unread > 0 ? `${label} · ${t("{0} unread", unread)}` : label);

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

  /** Icon-only mode: the account's other folders, in a menu beside the button. */
  function moreMenu(e: MouseEvent, account: string, others: ReturnType<typeof folderTree>["others"]) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    menu = {
      x: r.right + 4,
      y: r.top,
      items: others.map(({ f, depth }) => ({
        // em spaces: ordinary spaces would collapse
        label: "\u2003".repeat(depth) + f.name,
        icon: "folder",
        checked: active(account, f.path),
        hint: f.unread > 0 ? shortCount(f.unread) : undefined,
        action: () => app.openView({ kind: "folder", account, path: f.path }),
      })),
    };
  }

  function accountMenu(e: MouseEvent, account: string) {
    e.preventDefault();
    menu = { x: e.clientX, y: e.clientY, items: [{ label: t("Account color"), icon: "palette", items: colorItems(account) }] };
  }
</script>

<aside class="sidebar" class:mini>
  <div class="top">
    {#if !mini}
      <span class="brand"><img src="/favicon.png" alt="" /> Yatagarasu</span>
      <div class="spacer"></div>
    {/if}
    <button
      class="tb-btn"
      title={mini ? t("Expand sidebar (Ctrl+B)") : t("Collapse sidebar (Ctrl+B)")}
      aria-label={mini ? t("Expand sidebar") : t("Collapse sidebar")}
      aria-expanded={!mini}
      onclick={() => app.toggleSidebar()}
    >
      <Icon name="sidebar" size={16} />
    </button>
    {#if !mini}{@render refresh()}{/if}
  </div>

  <div class="modes" role="tablist" aria-orientation={mini ? "vertical" : "horizontal"}>
    <button role="tab" aria-selected={app.mode === "mail"} aria-label={t("Mail")} class:on={app.mode === "mail"} title={t("Mail (Ctrl+1)")} onclick={() => app.setMode("mail")}>
      <Icon name="envelope" size={14} />
      {#if !mini}{t("Mail")}{/if}
      {#if app.unreadInbox > 0 && app.mode !== "mail"}<span class="pill">{shortCount(app.unreadInbox)}</span>{/if}
    </button>
    <button role="tab" aria-selected={app.mode === "calendar"} aria-label={t("Calendar")} class:on={app.mode === "calendar"} title={t("Calendar (Ctrl+2)")} onclick={() => app.setMode("calendar")}>
      <Icon name="calendar" size={14} />
      {#if !mini}{t("Calendar")}{/if}
    </button>
  </div>

  {#if app.mode === "calendar"}
    <nav>
      {#each app.accounts.filter((a) => a.hasSecret) as acc (acc.id)}
        {@const list = cal.calendars.filter((c) => c.account === acc.id)}
        {@const err = cal.errors.find((e) => e.account === acc.id)}
        {#if list.length || err}
          {#if mini}
            <div class="mini-sep" title={acc.name || acc.email}></div>
          {:else}
            <div class="section" title={acc.email}>{acc.name || acc.email}</div>
          {/if}
          {#each list as c (c.url)}
            <button
              class="row cal-row"
              onclick={() => cal.toggle(c.url)}
              aria-pressed={!cal.hidden[c.url]}
              title={c.readOnly ? t("{0} (read-only)", c.name) : c.name}
            >
              <span class="box" class:off={cal.hidden[c.url]} style:--c={cal.colorOf(c.url)}>
                {#if !cal.hidden[c.url]}<Icon name="check" size={11} stroke={2.4} />{/if}
              </span>
              {#if !mini}
                <span class="label">{c.name}</span>
                {#if c.readOnly}<span class="ro" title={t("Read-only")}><Icon name="lock" size={12} /></span>{/if}
              {/if}
            </button>
          {/each}
          {#if err}
            {#if mini}
              <div class="mini-error" title={err.message}><Icon name="close" size={12} /></div>
            {:else}
              <div class="cal-error" title={err.message}>{err.message}</div>
            {/if}
          {/if}
        {/if}
      {/each}
      {#if !cal.calendars.length && !cal.errors.length}
        <div class="empty"><div class="spinner"></div></div>
      {/if}
    </nav>
  {:else}
  <nav>
    {#if multi}
      {#if !mini}<div class="section">{t("Mailboxes")}</div>{/if}
      <button
        class="row"
        class:active={app.view.kind === "unified"}
        title={mini ? tip(t("All Inboxes"), app.unreadInbox) : undefined}
        aria-label={mini ? t("All Inboxes") : undefined}
        onclick={() => app.openView({ kind: "unified" })}
      >
        <span class="ico"><Icon name="inbox" size={17} /></span>
        {#if !mini}<span class="label">{t("All Inboxes")}</span>{/if}
        {#if app.unreadInbox > 0}<span class="badge">{mini ? shortCount(app.unreadInbox) : app.unreadInbox}</span>{/if}
      </button>
    {/if}

    {#each app.accounts.filter((a) => a.hasSecret) as acc (acc.id)}
      {@const fs = app.folders[acc.id] ?? []}
      {@const tree = folderTree(fs)}
      {@const favorites = tree.favorites}
      {@const others = tree.others}
      {@const shut = multi && folded(acc.id)}
      {@const name = acc.name || acc.email}
      {#if multi && mini}
        {@const inbox = fs.find((f) => f.role === "inbox")?.unread ?? 0}
        <button
          class="avatar"
          class:shut
          style:--c={app.colors[acc.id] ?? avatarColor(acc.email)}
          title={shut ? t("{0}: show folders", name) : t("{0}: hide folders", name)}
          aria-label={name}
          aria-expanded={!shut}
          onclick={() => app.toggleAccountFolded(acc.id)}
          oncontextmenu={(e) => accountMenu(e, acc.id)}
        >
          {initials(name)}
          {#if shut && inbox > 0}<span class="dot" aria-hidden="true"></span>{/if}
        </button>
      {:else if multi}
        <button class="section toggle" title={acc.email} aria-expanded={!shut} onclick={() => app.toggleAccountFolded(acc.id)} oncontextmenu={(e) => accountMenu(e, acc.id)}>
          <span class="chev" class:closed={shut}><Icon name="chevronDown" size={11} /></span>
          {#if app.colors[acc.id]}<span class="acc-dot" style:background={app.colors[acc.id]}></span>{/if}
          {name}
        </button>
      {:else if favorites.length && !mini}
        <div class="section">{t("Favorites")}</div>
      {/if}
      <!-- kept in the page while folded, so it can slide; inert takes it out of the Tab order -->
      <div class="folders" class:shut inert={shut}>
        <div class="folders-inner">
          {#each favorites as { f, depth } (f.path)}
            {#if f.role}
              {@render row(acc.id, f.path, roleTitle[f.role] ?? f.name, roleIcon[f.role] ?? f.role, f.unread, depth)}
            {:else}
              {@render row(acc.id, f.path, f.name, "folder", f.unread, depth)}
            {/if}
          {/each}
          {#if others.length}
            {#if mini}
              {@const unread = others.reduce((n, { f }) => n + f.unread, 0)}
              {@const here = others.some(({ f }) => active(acc.id, f.path))}
              <button
                class="row"
                class:active={here}
                title={tip(t("Other folders"), unread)}
                aria-label={t("Other folders")}
                aria-haspopup="menu"
                onclick={(e) => moreMenu(e, acc.id, others)}
              >
                <span class="ico"><Icon name="folder" size={17} /></span>
                {#if unread > 0}<span class="badge">{shortCount(unread)}</span>{/if}
              </button>
            {:else}
              {#if !multi}<div class="section" title={acc.email}>{acc.email}</div>{/if}
              {#each others as { f, depth } (f.path)}
                {@render row(acc.id, f.path, f.name, "folder", f.unread, depth)}
              {/each}
            {/if}
          {/if}
          {#if !fs.length}
            <div class="empty"><div class="spinner"></div></div>
          {/if}
        </div>
      </div>
    {/each}
  </nav>
  {/if}

  <div class="bottom">
    {#if mini}{@render refresh()}{/if}
    <button class="tb-btn" title={t("Settings (Ctrl+,)")} aria-label={t("Settings")} onclick={() => (app.settingsOpen = true)}>
      <Icon name="gear" size={17} />
    </button>
    {#if aiName}
      <button
        class="provider"
        title={mini ? `${t("Default AI provider")}: ${aiName}` : t("Default AI provider")}
        aria-label={mini ? `${t("Default AI provider")}: ${aiName}` : undefined}
        onclick={() => { app.settingsTab = "ai"; app.settingsOpen = true; }}
      >
        <Icon name="sparkles" size={13} />
        {#if !mini}{aiName}{/if}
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

{#snippet refresh()}
  <button
    class="tb-btn"
    title={t("Refresh")}
    aria-label={t("Refresh")}
    onclick={() => (app.mode === "calendar" ? cal.load(true) : app.refreshAll())}
  >
    <Icon name="refresh" size={16} />
  </button>
{/snippet}

{#snippet row(account: string, path: string, label: string, icon: string, unread: number, depth: number)}
  <button
    class="row"
    class:active={active(account, path)}
    style:padding-left={mini ? null : `${10 + depth * 14}px`}
    title={mini ? tip(label, unread) : undefined}
    aria-label={mini ? label : undefined}
    onclick={() => app.openView({ kind: "folder", account, path })}
    oncontextmenu={(e) => folderMenu(e, account, path)}
  >
    <span class="ico" style:color={app.colorOf(account, path)}><Icon name={icon} size={17} /></span>
    {#if !mini}<span class="label">{label}</span>{/if}
    {#if unread > 0}<span class="badge">{mini ? shortCount(unread) : unread}</span>{/if}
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
  /* ---------- folding an account: the list slides closed ---------- */
  .folders {
    display: grid;
    grid-template-rows: 1fr;
    transition: grid-template-rows 0.16s ease;
  }
  .folders.shut {
    grid-template-rows: 0fr;
  }
  .folders-inner {
    min-height: 0;
    overflow: hidden;
  }

  /* ---------- icon-only mode (issue #7) ----------
     Its own layout, not the wide one with the text taken away: one centered
     column of 36 px targets, unread counts as small badges on the icons and
     accounts as monogram buttons that fold their folders. */
  .mini .top {
    justify-content: center;
    padding: 0;
  }
  .mini .modes {
    flex-direction: column;
    gap: 2px;
    margin: 0 8px 6px;
  }
  .mini .modes button {
    position: relative;
    flex: none;
    height: 28px;
  }
  .mini .modes .pill {
    position: absolute;
    top: -3px;
    right: -5px;
    font-size: 9.5px;
    line-height: 14px;
    padding: 0 4px;
    box-shadow: 0 0 0 1.5px var(--bg-sidebar);
  }
  .mini nav {
    padding: 0 8px 10px;
    scrollbar-width: none;
  }
  /* the slide's clipping box reaches into the nav padding, or it would cut the badges */
  .mini .folders-inner {
    margin: 0 -8px;
    padding: 0 8px;
  }
  .mini .row {
    position: relative;
    justify-content: center;
    gap: 0;
    height: 32px;
    padding: 0;
    margin-bottom: 1px;
  }
  .mini .badge {
    position: absolute;
    /* out to the corner, into the nav padding: the icon stays readable */
    top: 0;
    right: -6px;
    min-width: 15px;
    padding: 0 3px;
    border-radius: 8px;
    font-size: 9.5px;
    line-height: 14px;
    text-align: center;
    color: #fff;
    background: var(--accent);
    box-shadow: 0 0 0 1.5px var(--bg-sidebar);
  }
  .mini .row.active .badge {
    box-shadow: none;
  }
  .avatar {
    position: relative;
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    margin: 12px auto 6px;
    border-radius: 50%;
    background: var(--c);
    color: #fff;
    font-size: 10.5px;
    font-weight: 600;
    letter-spacing: 0.02em;
    transition: opacity 0.12s, box-shadow 0.12s;
  }
  .avatar:hover {
    box-shadow: 0 0 0 2px var(--bg-sidebar), 0 0 0 3.5px var(--c);
  }
  .avatar.shut {
    opacity: 0.55;
  }
  .avatar.shut:hover {
    opacity: 1;
  }
  .avatar .dot {
    position: absolute;
    top: -1px;
    right: -1px;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--accent);
    box-shadow: 0 0 0 1.5px var(--bg-sidebar);
  }
  .mini-sep {
    height: 0.5px;
    margin: 10px 6px;
    background: var(--separator);
  }
  .mini-error {
    display: grid;
    place-items: center;
    height: 20px;
    color: var(--danger);
  }
  .mini .cal-row .box {
    margin: 0;
  }
  .mini .bottom {
    flex-direction: column;
    gap: 2px;
    padding: 8px 0;
  }
  .mini .provider {
    padding: 6px;
  }
</style>
