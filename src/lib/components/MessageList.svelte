<script lang="ts">
  import { app } from "#lib/state.svelte.js";
  import { displayName, errorText, msgKey } from "#lib/api.js";
  import { shortDate } from "#lib/format.js";
  import { streamAi, type AiStream } from "#lib/ai.js";
  import { categories, parseTriage, triagePrompt, type Category, type Triage } from "#lib/triage.js";
  import Icon from "./Icon.svelte";
  import ContextMenu, { type MenuItem } from "./ContextMenu.svelte";
  import { exportItems, moveToItems, pickedMenuItems } from "#lib/menus.js";
  import type { MessageSummary } from "#lib/api.js";
  import { t, tn } from "#lib/i18n/index.js";

  let { searchInput = $bindable() }: { searchInput?: HTMLInputElement } = $props();

  let role = $derived(app.viewRole);
  let showRecipient = $derived(role === "sent" || role === "drafts");
  let multi = $derived(app.view.kind === "unified");
  let subtitle = $derived.by(() => {
    if (app.multi) return tn("{0} message selected", "{0} messages selected", app.pickedMessages.length);
    if (app.search) return `${tn("{0} result", "{0} results", app.messages.length)}${app.searchingServer ? ` · ${t("searching the server…")}` : ""}`;
    const parts = [tn("{0} message", "{0} messages", app.total)];
    if (app.viewUnread) parts.push(t("{0} unread", app.viewUnread));
    return parts.join(", ");
  });

  // categories present in the list, for the filters
  let present = $derived.by(() => {
    const counts = new Map<Category, number>();
    for (const m of app.messages) {
      const k = app.triageKey(m);
      const t = k ? app.triage[k] : undefined;
      if (t) counts.set(t.cat, (counts.get(t.cat) ?? 0) + 1);
    }
    return (Object.keys(categories) as Category[]).filter((c) => counts.has(c)).map((c) => ({ c, n: counts.get(c)! }));
  });

  let debounce: ReturnType<typeof setTimeout>;
  function onSearch() {
    clearTimeout(debounce);
    debounce = setTimeout(() => app.loadMessages(), 350);
  }

  // Virtualized list: the DOM holds only the visible rows plus a margin, even
  // with thousands of messages. Heights are fixed and depend only on the data
  // (with or without the label row), so positions are computed without
  // measuring anything.
  const ROW = 88;
  const ROW_TAGS = 107;
  const OVERSCAN = 8;
  /** space above and below the rows, inside the scroll area */
  const PAD_TOP = 4;
  const PAD_BOTTOM = 8;
  let scroller = $state<HTMLElement>();
  let sentinel = $state<HTMLElement>();
  let viewTop = $state(0);
  let viewHeight = $state(900);

  let heights = $derived(app.visibleMessages.map((m) => (multi || tagOf(m) ? ROW_TAGS : ROW)));
  let offsets = $derived.by(() => {
    const o = new Float64Array(heights.length + 1);
    for (let i = 0; i < heights.length; i++) o[i + 1] = o[i] + heights[i];
    return o;
  });
  /** index of the row containing coordinate `y` */
  function rowAt(y: number) {
    let lo = 0;
    let hi = heights.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (offsets[mid] <= y) lo = mid;
      else hi = mid - 1;
    }
    return Math.max(0, lo);
  }
  let start = $derived(heights.length ? Math.max(0, rowAt(viewTop - PAD_TOP) - OVERSCAN) : 0);
  let end = $derived(heights.length ? Math.min(heights.length, rowAt(viewTop - PAD_TOP + viewHeight) + 1 + OVERSCAN) : 0);
  let rows = $derived(app.visibleMessages.slice(start, end));

  // scroll position read at most once per frame
  let frame = 0;
  function onScroll() {
    if (frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      if (scroller) viewTop = scroller.scrollTop;
    });
  }
  $effect(() => {
    if (!scroller) return;
    const el = scroller;
    const ro = new ResizeObserver(() => (viewHeight = el.clientHeight));
    ro.observe(el);
    return () => {
      ro.disconnect();
      cancelAnimationFrame(frame);
      frame = 0;
    };
  });
  // new list (different folder or search): start again from the top
  $effect(() => {
    app.view;
    app.search;
    app.triageFilter;
    if (scroller) scroller.scrollTop = viewTop = 0;
  });
  // the selected message (also with j/k, or the end moved by Shift+arrows) stays visible
  $effect(() => {
    const key = app.picked.length ? app.cursor : app.selected;
    if (!key || !scroller) return;
    const i = app.visibleMessages.findIndex((m) => msgKey(m) === key);
    if (i < 0) return;
    const top = PAD_TOP + offsets[i];
    const bottom = PAD_TOP + offsets[i + 1];
    const el = scroller;
    if (top < el.scrollTop) el.scrollTop = viewTop = top;
    else if (bottom > el.scrollTop + el.clientHeight) el.scrollTop = viewTop = bottom - el.clientHeight;
  });

  // infinite scroll: a sentinel at the bottom watched by the browser. The
  // observer is recreated when the list changes, so if the sentinel is still
  // visible it loads the next page.
  $effect(() => {
    app.messages.length;
    if (!scroller || !sentinel) return;
    const io = new IntersectionObserver((e) => e.some((x) => x.isIntersecting) && app.loadMore(), {
      root: scroller,
      rootMargin: "0px 0px 300px 0px",
    });
    io.observe(sentinel);
    return () => io.disconnect();
  });

  function tagOf(m: (typeof app.messages)[number]): Triage | undefined {
    const k = app.triageKey(m);
    return k ? app.triage[k] : undefined;
  }

  // quick menu on right click, as in Apple Mail: on a multi-selection it acts on all of it
  let menu = $state<{ x: number; y: number; m: MessageSummary } | null>(null);
  let menuForPicked = $derived(!!menu && app.multi && app.pickedSet.has(msgKey(menu.m)));

  /** Click with Ctrl (add/remove) or Shift (range), as in Apple Mail and Thunderbird. */
  function onRowClick(e: MouseEvent, m: MessageSummary) {
    if (e.shiftKey) app.pickRange(m);
    else if (e.ctrlKey || e.metaKey) app.pickToggle(m);
    else {
      app.clearPicked();
      app.select(m);
    }
  }
  function isSelected(key: string) {
    return app.picked.length ? app.pickedSet.has(key) : app.selected === key;
  }

  async function withFull(m: MessageSummary, f: (full: NonNullable<typeof app.message>) => void) {
    const full = await app.fullMessage(m);
    if (full) f(full);
  }

  function menuItems(m: MessageSummary): MenuItem[] {
    if (menuForPicked) return pickedMenuItems();
    const role = app.folderOf(m.account, m.folder)?.role;
    const folders = moveToItems(m.account, m.folder, (path) => app.moveToFolder(m, path));
    const items: MenuItem[] = [
      { label: t("Reply"), icon: "reply", hint: "Ctrl+R", action: () => withFull(m, (x) => app.reply(x)) },
      { label: t("Reply All"), icon: "replyAll", hint: "Ctrl+⇧R", action: () => withFull(m, (x) => app.reply(x, true)) },
      { label: t("Forward"), icon: "forward", hint: "Ctrl+⇧F", action: () => withFull(m, (x) => app.forward(x)) },
      "sep",
      m.seen
        ? { label: t("Mark as unread"), icon: "envelope", action: () => app.toggleSeen(m) }
        : { label: t("Mark as read"), icon: "envelopeOpen", action: () => app.toggleSeen(m) },
      { label: m.flagged ? t("Unflag") : t("Flag"), icon: "flag", action: () => app.toggleFlag(m) },
      "sep",
    ];
    if (role !== "archive" && role !== "all") items.push({ label: t("Archive"), icon: "archive", hint: "E", action: () => app.moveTo(m, "archive") });
    if (role !== "junk") items.push({ label: t("Move to Junk"), icon: "junk", action: () => app.moveTo(m, "junk") });
    items.push({
      label: t("Move to"),
      icon: "folder",
      disabled: !folders.length,
      items: folders,
    });
    items.push({ label: t("Export"), icon: "download", items: exportItems(m) });
    items.push("sep", { label: t("Delete"), icon: "trash", hint: t("Del"), danger: true, disabled: role === "trash", action: () => app.moveTo(m, "trash") });
    return items;
  }

  let accountLabels = $derived(new Map(app.accounts.map((a) => [a.id, a.name || a.email])));

  let triaging = $state<AiStream | null>(null);
  /** AI triage of the visible messages not classified yet (at most 30 at a time). */
  async function runTriage() {
    if (triaging) return triaging.cancel();
    const todo = app.messages.filter((m) => app.triageKey(m) && !tagOf(m)).slice(0, 30);
    if (!todo.length) return app.notify(t("The visible messages are already sorted"));
    let out = "";
    triaging = streamAi(triagePrompt(todo), null, (chunk) => (out += chunk));
    try {
      await triaging.done;
      const res = parseTriage(out, todo.length);
      const entries: Record<string, Triage> = {};
      res.forEach((tr, n) => (entries[app.triageKey(todo[n - 1])!] = tr));
      app.setTriage(entries);
      app.notify(res.size ? tn("{0} message sorted", "{0} messages sorted", res.size) : t("The AI did not return a valid classification"), res.size ? "info" : "error");
    } catch (e) {
      if (e !== t("Cancelled")) app.notify(errorText(e), "error");
    } finally {
      triaging = null;
    }
  }
</script>

<section class="list">
  <header>
    <div class="titles">
      <h1>{app.viewTitle}</h1>
      <p>{subtitle}</p>
    </div>
    <button class="tb-btn" class:busy={triaging} title={triaging ? t("Stop sorting") : t("Sort with AI")} aria-label={t("Sort with AI")} onclick={runTriage}>
      {#if triaging}<div class="spinner"></div>{:else}<Icon name="sparkles" size={17} />{/if}
    </button>
    <button class="tb-btn" title={t("New message (Ctrl+N)")} aria-label={t("New message")} onclick={() => app.compose()}>
      <Icon name="compose" size={19} />
    </button>
  </header>

  <div class="search">
    <span class="sicon"><Icon name="search" size={14} /></span>
    <input
      bind:this={searchInput}
      class="field"
      placeholder={multi ? t("Search all mailboxes") : t("Search")}
      bind:value={app.search}
      oninput={onSearch}
      onkeydown={(e) => {
        if (e.key === "Escape") {
          app.search = "";
          app.loadMessages();
          (e.currentTarget as HTMLInputElement).blur();
        }
      }}
    />
    {#if present.length}
      <div class="filters">
        <button class="fchip" class:on={!app.triageFilter} onclick={() => (app.triageFilter = null)}>{t("All")}</button>
        {#each present as p (p.c)}
          <button
            class="fchip"
            class:on={app.triageFilter === p.c}
            style:--c={categories[p.c].color}
            onclick={() => (app.triageFilter = app.triageFilter === p.c ? null : p.c)}
          >
            <span class="cdot"></span>{categories[p.c].label} <span class="n">{p.n}</span>
          </button>
        {/each}
      </div>
    {/if}
  </div>

  <div class="scroller" bind:this={scroller} onscroll={onScroll}>
    <div class="rows" style:padding-top="{PAD_TOP + (offsets[start] ?? 0)}px" style:padding-bottom="{PAD_BOTTOM + (offsets[heights.length] ?? 0) - (offsets[end] ?? 0)}px">
    {#each rows as m, j (msgKey(m))}
      {@const key = msgKey(m)}
      {@const who = showRecipient ? (m.to[0] ? displayName(m.to[0]) : t("No recipient")) : displayName(m.from)}
      {@const tag = tagOf(m)}
      <button
        class="item"
        class:selected={isSelected(key)}
        class:unread={!m.seen}
        class:menu-target={menu && !menuForPicked && msgKey(menu.m) === key}
        style:height="{heights[start + j]}px"
        aria-pressed={isSelected(key)}
        onmousedown={(e) => e.shiftKey && e.preventDefault()}
        onclick={(e) => onRowClick(e, m)}
        ondblclick={(e) => !e.shiftKey && !e.ctrlKey && !e.metaKey && app.toggleSeen(m)}
        oncontextmenu={(e) => {
          e.preventDefault();
          // right click outside the selection: the menu is for that message only
          if (app.multi && !app.pickedSet.has(key)) app.clearPicked();
          menu = { x: e.clientX, y: e.clientY, m };
        }}
      >
        <span class="gutter">
          {#if !m.seen}<span class="dot"></span>{/if}
          {#if m.answered}<span class="answered"><Icon name="reply" size={11} stroke={2} /></span>{/if}
        </span>
        <span class="content">
          <span class="line1">
            <span class="from">{who}</span>
            {#if m.hasAttachments}<span class="meta"><Icon name="paperclip" size={12} /></span>{/if}
            {#if m.flagged}<span class="flag"><Icon name="flag" size={12} fill /></span>{/if}
            <span class="date">{shortDate(m.date)}</span>
          </span>
          <span class="subject">{m.subject || t("(no subject)")}</span>
          <span class="preview">{m.preview}</span>
          {#if tag || multi}
            <span class="tags">
              {#if tag}
                <span class="tag" style:--c={categories[tag.cat].color} title={tag.why}>{categories[tag.cat].label}</span>
              {/if}
              {#if multi}<span class="acct" style:color={app.colorOf(m.account)}>{accountLabels.get(m.account) ?? ""}</span>{/if}
            </span>
          {/if}
        </span>
      </button>
    {:else}
      {#if !app.loadingList}
        <div class="empty">{app.search ? (app.searchingServer ? t("Searching the server…") : t("No results")) : app.triageFilter ? t("No messages in this category") : t("No messages")}</div>
      {/if}
    {/each}
    </div>
    {#if app.loadingList}
      <div class="loading"><div class="spinner"></div></div>
    {/if}
    <div class="sentinel" bind:this={sentinel}></div>
  </div>
</section>

{#if menu}
  <ContextMenu x={menu.x} y={menu.y} items={menuItems(menu.m)} onclose={() => (menu = null)} />
{/if}

<style>
  .list {
    display: flex;
    flex-direction: column;
    height: 100%;
    background: var(--bg);
    border-right: 0.5px solid var(--separator);
    min-width: 0;
  }
  header {
    height: 52px;
    flex-shrink: 0;
    display: flex;
    align-items: center;
    padding: 0 10px 0 16px;
  }
  .titles {
    flex: 1;
    min-width: 0;
    align-self: stretch;
    display: flex;
    flex-direction: column;
    justify-content: center;
  }
  h1 {
    margin: 0;
    font-size: 14px;
    font-weight: 700;
    letter-spacing: -0.01em;
  }
  p {
    margin: 0;
    font-size: 11px;
    color: var(--text-2);
  }
  .search {
    position: relative;
    padding: 0 12px 8px;
    border-bottom: 0.5px solid var(--separator);
  }
  .search .field {
    height: 28px;
    padding-left: 28px;
    border-radius: 8px;
  }
  .sicon {
    position: absolute;
    left: 21px;
    top: 7px;
    color: var(--text-3);
    display: flex;
  }
  .scroller {
    flex: 1;
    overflow-y: auto;
    padding: 0 8px;
  }
  .item {
    display: flex;
    width: 100%;
    text-align: left;
    padding: 9px 10px 10px 0;
    border-radius: 8px;
    position: relative;
    /* fixed height (see ROW/ROW_TAGS): the virtual list computes the positions */
    box-sizing: border-box;
    overflow: hidden;
    contain: layout style paint;
  }
  .sentinel {
    height: 1px;
  }
  .item:not(.selected) + .item:not(.selected)::before {
    content: "";
    position: absolute;
    left: 22px;
    right: 6px;
    top: 0;
    height: 1px;
    background: var(--separator);
    opacity: 0.6;
  }
  .item:hover:not(.selected) {
    background: var(--bg-hover);
  }
  .item.menu-target:not(.selected) {
    box-shadow: inset 0 0 0 2px var(--accent);
  }
  .item.selected {
    background: var(--accent);
    color: #fff;
  }
  .gutter {
    width: 22px;
    flex-shrink: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    padding-top: 4px;
    gap: 4px;
  }
  .dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    background: var(--accent);
  }
  .selected .dot {
    background: #fff;
  }
  .answered {
    color: var(--text-3);
    display: flex;
  }
  .content {
    min-width: 0;
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }
  .line1 {
    display: flex;
    align-items: center;
    gap: 5px;
  }
  .from {
    flex: 1;
    font-weight: 600;
    font-size: 13px;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .date,
  .meta {
    font-size: 11.5px;
    color: var(--text-2);
    flex-shrink: 0;
    display: flex;
  }
  .flag {
    color: var(--flag);
    display: flex;
  }
  .subject {
    font-size: 12.5px;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .unread .subject {
    font-weight: 500;
  }
  .preview {
    font-size: 12.5px;
    color: var(--text-2);
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    line-height: 1.35;
  }
  .selected .date,
  .selected .meta,
  .selected .preview,
  .selected .answered,
  .selected .flag {
    color: rgba(255, 255, 255, 0.82);
  }
  .filters {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    margin-top: 7px;
  }
  .fchip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 22px;
    padding: 0 9px;
    border-radius: 11px;
    background: var(--bg-input);
    font-size: 11.5px;
    font-weight: 500;
    color: var(--text-2);
  }
  .fchip.on {
    background: var(--accent);
    color: #fff;
  }
  .fchip .n {
    opacity: 0.7;
    font-variant-numeric: tabular-nums;
  }
  .cdot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--c);
  }
  .tags {
    display: flex;
    gap: 6px;
    align-items: center;
    margin-top: 3px;
    min-width: 0;
  }
  .tag {
    font-size: 10.5px;
    font-weight: 600;
    padding: 1px 7px;
    border-radius: 5px;
    color: var(--c);
    background: color-mix(in srgb, var(--c) 15%, transparent);
    flex-shrink: 0;
  }
  .acct {
    font-size: 11px;
    color: var(--text-3);
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .selected .tag {
    color: #fff;
    background: rgba(255, 255, 255, 0.22);
  }
  .selected .acct {
    color: rgba(255, 255, 255, 0.75);
  }
  .empty {
    text-align: center;
    color: var(--text-3);
    padding: 60px 0;
    font-size: 14px;
  }
  .loading {
    display: grid;
    place-items: center;
    padding: 16px;
  }
</style>
