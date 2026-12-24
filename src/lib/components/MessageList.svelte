<script lang="ts">
  import { tick, untrack } from "svelte";
  import { app } from "#lib/state.svelte.js";
  import { displayName, errorText, msgKey } from "#lib/api.js";
  import { shortDate } from "#lib/format.js";
  import { streamAi, wasCancelled, type AiStream } from "#lib/ai.js";
  import { categories, parseTriage, triagePrompt, type Category, type Triage } from "#lib/triage.js";
  import Icon from "./Icon.svelte";
  import ContextMenu, { type MenuItem } from "./ContextMenu.svelte";
  import { exportItems, moveToItems, pickedMenuItems } from "#lib/menus.js";
  import { addsToSelection, press } from "#lib/keys.js";
  import type { MessageSummary } from "#lib/api.js";
  import { t, tn } from "#lib/i18n/index.js";

  let role = $derived(app.viewRole);
  let showRecipient = $derived(role === "sent" || role === "drafts");
  let multi = $derived(app.view.kind === "unified");
  let subtitle = $derived.by(() => {
    if (app.multi) return tn("{0} message selected", "{0} messages selected", app.pickedMessages.length);
    if (app.listSearch) return `${tn("{0} result", "{0} results", app.messages.length)}${app.searchingServer ? ` · ${t("searching the server…")}` : ""}`;
    // not loaded yet, or not at all: how many there are is not known
    if (!app.messages.length && (app.loadingList || app.listTrouble.length)) return "";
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

  // what the list lacks because a server does not answer
  let trouble = $derived(app.listTrouble);
  let stale = $derived.by(() => {
    if (!trouble.length || !app.messages.length) return null;
    if (app.search) return t("Only the saved mail was searched");
    return multi ? t("Not up to date: {0}", trouble.map(({ account }) => account.name || account.email).join(", ")) : t("Not up to date");
  });
  let retrying = $state(false);
  async function retry() {
    retrying = true;
    await app.refreshAll().finally(() => (retrying = false));
  }

  let debounce: ReturnType<typeof setTimeout>;
  function onSearch() {
    clearTimeout(debounce);
    debounce = setTimeout(() => app.loadMessages(), 350);
  }

  // Virtualized list: the DOM holds only the visible rows plus a margin, even
  // with thousands of messages. Every row has the same height (two lines if the
  // user wants more room), so positions are computed without measuring anything.
  let roomy = $derived(app.prefs.density === "comfortable");
  let ROW = $derived(roomy ? 54 : 34);
  const OVERSCAN = 8;
  /** space above and below the rows, inside the scroll area */
  const PAD_TOP = 4;
  const PAD_BOTTOM = 8;
  let scroller = $state<HTMLElement>();
  let sentinel = $state<HTMLElement>();
  let viewTop = $state(0);
  let viewHeight = $state(900);

  let heights = $derived(app.visibleMessages.map(() => ROW));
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
  function moveTo(top: number) {
    if (!scroller) return;
    scroller.scrollTop = top;
    viewTop = scroller.scrollTop;
  }
  let chosen = $derived(app.picked.length ? app.cursor : app.selected);
  /** the chosen message, once it has been brought into view */
  let brought: string | null = null;
  /** the row at the top of the view, to find it again when the list changes; null at the top of the list */
  let place: { key: string; top: number } | null = null;
  // another list (folder, search, category): from the top
  $effect(() => {
    app.listOf;
    app.triageFilter;
    untrack(() => {
      moveTo(0);
      place = null;
      // the results of a search are read from the first; elsewhere the message still open is looked for
      brought = app.search ? chosen : null;
    });
  });
  // the same list, with new mail, longer or with other rows: who has scrolled keeps the place
  $effect(() => {
    const list = app.visibleMessages;
    ROW;
    untrack(() => {
      const i = place ? list.findIndex((m) => msgKey(m) === place!.key) : -1;
      if (i >= 0 && offsets[i] !== place!.top) moveTo(viewTop + offsets[i] - place!.top);
    });
  });
  $effect(() => {
    const i = viewTop - PAD_TOP >= ROW ? rowAt(viewTop - PAD_TOP) : -1;
    const m = app.visibleMessages[i];
    place = m ? { key: msgKey(m), top: offsets[i] } : null;
  });
  // the message chosen (also with j/k, or the end moved by Shift+arrows) comes into view: when it is
  // chosen, not whenever the list changes, or scrolling away from it would be impossible
  $effect(() => {
    app.listOf;
    app.triageFilter;
    const key = chosen;
    if (!key) brought = null;
    if (!key || !scroller || key === brought) return;
    const i = app.visibleMessages.findIndex((m) => msgKey(m) === key);
    if (i < 0) return;
    brought = key;
    const top = PAD_TOP + offsets[i];
    const bottom = PAD_TOP + offsets[i + 1];
    const el = scroller;
    if (top < el.scrollTop) moveTo(top);
    else if (bottom > el.scrollTop + el.clientHeight) moveTo(bottom - el.clientHeight);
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
    else if (addsToSelection(e)) app.pickToggle(m);
    else {
      app.clearPicked();
      app.select(m);
    }
  }
  function isSelected(key: string) {
    return app.picked.length ? app.pickedSet.has(key) : app.selected === key;
  }

  // The list is one Tab stop, on the chosen row; the arrows move it. The focus
  // follows them, unless it is somewhere else (the reader, the assistant).
  // With the chosen row scrolled away, the stop is the first one in view.
  let currentKey = $derived.by(() => {
    if (chosen && rows.some((m) => msgKey(m) === chosen)) return chosen;
    const first = app.visibleMessages[rowAt(viewTop - PAD_TOP + ROW - 1)];
    return first ? msgKey(first) : null;
  });
  const focusRow = (key: string | null) => [...(scroller?.querySelectorAll<HTMLElement>("[data-key]") ?? [])].find((x) => x.dataset.key === key)?.focus({ preventScroll: true });
  $effect(() => {
    const key = chosen;
    if (!key) return;
    tick().then(() => {
      const at = document.activeElement;
      if (at === document.body || scroller?.contains(at)) focusRow(key);
    });
  });
  // The row with the focus leaves the page when it is scrolled far away, and would take the focus with
  // it (no event says so): it passes to the list itself, so that Page Down works more than once.
  let focusInside = false;
  $effect(() => {
    rows;
    if (focusInside && document.activeElement === document.body) scroller?.focus({ preventScroll: true });
  });

  /** What changes in the list while the focus is elsewhere, for a screen reader. */
  let news = $derived.by(() => {
    if (app.listSearch && !app.multi && !app.loadingList && !app.searchingServer) return [subtitle, stale].filter(Boolean).join(". ");
    return stale ?? "";
  });

  /** A row in words: what the marks and colours say. */
  function spoken(m: MessageSummary, who: string, tag: Triage | undefined) {
    return [
      !m.seen && t("Unread"),
      who,
      m.subject || t("(no subject)"),
      shortDate(m.date),
      m.answered && t("Answered"),
      m.flagged && t("Flagged"),
      m.hasAttachments && t("Has attachments"),
      tag && categories[tag.cat].label,
      multi && accountLabels.get(m.account),
    ]
      .filter(Boolean)
      .join(", ");
  }

  function clearSearch() {
    app.search = "";
    app.loadMessages();
  }

  const hint = (all: boolean) => app.replyKeys(all).join("+").replace("Shift+", "⇧");
  function menuItems(m: MessageSummary): MenuItem[] {
    if (menuForPicked) return pickedMenuItems();
    const role = app.folderOf(m.account, m.folder)?.role;
    const folders = moveToItems(m.account, m.folder, (path) => app.moveToFolder(m, path));
    const items: MenuItem[] = [
      { label: t("Reply"), icon: "reply", hint: hint(false), action: () => app.withFull(m, (x) => app.reply(x)) },
      { label: t("Reply All"), icon: "replyAll", hint: hint(true), action: () => app.withFull(m, (x) => app.reply(x, true)) },
      { label: t("Forward"), icon: "forward", hint: "Ctrl+⇧F", action: () => app.withFull(m, (x) => app.forward(x)) },
      "sep",
      m.seen
        ? { label: t("Mark as unread"), icon: "envelope", hint: "U", action: () => app.toggleSeen(m, false) }
        : { label: t("Mark as read"), icon: "envelopeOpen", hint: "U", action: () => app.toggleSeen(m, true) },
      { label: m.flagged ? t("Unflag") : t("Flag"), icon: "flag", hint: "L", action: () => app.toggleFlag(m, !m.flagged) },
      "sep",
    ];
    if (role !== "archive" && role !== "all") items.push({ label: t("verb|Archive"), icon: "archive", hint: "E", action: () => app.moveTo(m, "archive") });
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
  /** account mark: the colour the user chose, else one of the six account colours */
  let accountMarks = $derived(new Map(app.accounts.map((a) => [a.id, app.markOf(a.id).color])));

  let triaging = $state<AiStream | null>(null);
  /** AI triage of the visible messages not classified yet (at most 30 at a time). */
  async function runTriage() {
    if (triaging) return triaging.cancel();
    // no AI to ask: the assistant says why and what to do
    if (!(await app.aiUsable())) return void (app.aiOpen = true);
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
      if (!wasCancelled(e)) app.notify(errorText(e), "error");
    } finally {
      triaging = null;
    }
  }
</script>

<section class="list" aria-label={t("Message list")}>
  <p class="sr-only" role="status">{news}</p>
  <header>
    <div class="titles">
      <h1>{app.viewTitle}</h1>
      <p>{subtitle}</p>
    </div>
    <button class="tb-btn" class:busy={triaging} title={triaging ? t("Stop sorting") : t("Sort with AI")} aria-label={t("Sort with AI")} onclick={runTriage}>
      {#if triaging}<div class="spinner"></div>{:else}<Icon name="sort" size={16} />{/if}
    </button>
  </header>

  <div class="search">
    <label class="sfield">
      <span class="sicon"><Icon name="search" size={14} /></span>
      <input
        placeholder={multi ? t("Search all mailboxes") : t("Search")}
        aria-label={multi ? t("Search all mailboxes") : t("Search")}
        bind:value={app.search}
        oninput={onSearch}
        onkeydown={(e) => {
          if (e.key === "Escape" && press(e)) {
            clearSearch();
            (e.currentTarget as HTMLInputElement).blur();
          }
        }}
      />
      {#if app.search}
        <button class="clear" aria-label={t("Clear the search")} title={t("Clear the search")} onclick={clearSearch}><Icon name="close" size={12} /></button>
      {:else}
        <kbd>Ctrl F</kbd>
      {/if}
    </label>
    {#if stale}
      <p class="stale" title={app.troubleText}>
        <Icon name="junk" size={13} />
        <span>{stale}</span>
        <button disabled={retrying} onclick={retry}>{retrying ? t("Updating…") : t("Try again")}</button>
      </p>
    {/if}
    {#if present.length}
      <div class="filters" role="group" aria-label={t("Filter by category")}>
        <button class="fchip" class:on={!app.triageFilter} aria-pressed={!app.triageFilter} onclick={() => (app.triageFilter = null)}>{t("All")}</button>
        {#each present as p (p.c)}
          <button
            class="fchip"
            class:on={app.triageFilter === p.c}
            aria-pressed={app.triageFilter === p.c}
            style:--c={categories[p.c].color}
            onclick={() => (app.triageFilter = app.triageFilter === p.c ? null : p.c)}
          >
            <span class="cdot"></span>{categories[p.c].label} <span class="n">{p.n}</span>
          </button>
        {/each}
      </div>
    {/if}
  </div>

  <div class="scroller" bind:this={scroller} tabindex="-1" onscroll={onScroll} onfocusin={() => (focusInside = true)} onfocusout={() => (focusInside = false)}>
    {#if app.visibleMessages.length}
      <div class="rows" role="listbox" aria-label={app.viewTitle} aria-multiselectable="true" aria-busy={app.loadingList} style:padding-top="{PAD_TOP + (offsets[start] ?? 0)}px" style:padding-bottom="{PAD_BOTTOM + (offsets[heights.length] ?? 0) - (offsets[end] ?? 0)}px">
      {#each rows as m, n (msgKey(m))}
        {@const key = msgKey(m)}
        {@const who = showRecipient ? (m.to[0] ? displayName(m.to[0]) : t("No recipient")) : displayName(m.from)}
        {@const tag = tagOf(m)}
        <button
          class="item"
          class:selected={isSelected(key)}
          class:unread={!m.seen}
          class:roomy
          class:menu-target={menu && !menuForPicked && msgKey(menu.m) === key}
          role="option"
          aria-selected={isSelected(key)}
          aria-setsize={app.visibleMessages.length}
          aria-posinset={start + n + 1}
          aria-label={spoken(m, who, tag)}
          tabindex={key === currentKey ? 0 : -1}
          data-key={key}
          onmousedown={(e) => e.shiftKey && e.preventDefault()}
          onclick={(e) => onRowClick(e, m)}
          ondblclick={(e) => !e.shiftKey && !addsToSelection(e) && app.toggleSeen(m)}
          oncontextmenu={(e) => {
            e.preventDefault();
            // right click outside the selection: the menu is for that message only
            if (app.multi && !app.pickedSet.has(key)) app.clearPicked();
            menu = { x: e.clientX, y: e.clientY, m };
          }}
        >
          <span class="gutter">
            {#if !m.seen}<span class="dot"></span>{:else if m.answered}<span class="answered" title={t("Answered")}><Icon name="reply" size={11} stroke={2} /></span>{/if}
          </span>
          <span class="from">{who}</span>
          <span class="subject">{m.subject || t("(no subject)")}{#if roomy && m.preview}<span class="preview">{m.preview}</span>{/if}</span>
          <span class="marks">
            {#if tag}<span class="tag" style:--c={categories[tag.cat].color} title="{categories[tag.cat].label}: {tag.why}"></span>{/if}
            {#if m.flagged}<span class="flag" title={t("Flagged")}><Icon name="flag" size={12} fill /></span>{/if}
            {#if m.hasAttachments}<span class="clip" title={t("Has attachments")}><Icon name="paperclip" size={12} /></span>{/if}
            {#if multi}<span class="acct" style:background={accountMarks.get(m.account)} title={accountLabels.get(m.account) ?? ""}></span>{/if}
          </span>
          <span class="date">{shortDate(m.date)}</span>
        </button>
      {/each}
      </div>
    {/if}
    {#if !rows.length && !app.loadingList}
      {#if trouble.length && !app.messages.length}
        <div class="empty" role="alert">
          <b>{app.search ? t("No results in the saved mail") : t("The messages could not be loaded")}</b>
          <span class="why">{app.troubleText}</span>
          <button class="btn" disabled={retrying} onclick={retry}><Icon name="refresh" size={14} />{t("Try again")}</button>
        </div>
      {:else}
        <div class="empty">
          {#if app.search}
            {app.searchingServer ? t("Searching the server…") : t("No results")}
          {:else if app.triageFilter}
            {t("No messages in this category")}
          {:else}
            <b>{t("All caught up")}</b>
            <span>{t("No messages here.")}</span>
          {/if}
        </div>
      {/if}
    {/if}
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
    background: var(--island);
  }
  header {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 12px 12px 0 16px;
  }
  .titles {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: baseline;
    gap: 8px;
  }
  h1 {
    margin: 0;
    font-size: 14px;
    line-height: 20px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .titles p {
    /* in a narrow list the count gives way before the name of the mailbox */
    flex-shrink: 1000;
    margin: 0;
    font-size: 12px;
    color: var(--text-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .busy {
    color: var(--accent-text);
  }
  .search {
    padding: 10px 12px 8px;
  }
  .sfield {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 32px;
    padding: 0 8px 0 10px;
    border-radius: 8px;
    background: var(--bg-hover);
    box-shadow: inset 0 0 0 1px var(--field-edge);
    color: var(--text-2);
  }
  .sfield:focus-within {
    box-shadow: inset 0 0 0 1px var(--accent);
  }
  .sicon {
    display: flex;
  }
  .sfield input {
    flex: 1;
    min-width: 0;
    border: 0;
    outline: 0;
    background: transparent;
    color: var(--text);
  }
  .sfield input::placeholder {
    color: var(--text-3);
  }
  .clear {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    border-radius: 6px;
  }
  .clear:hover {
    background: var(--bg-selected-muted);
    color: var(--text);
  }
  .stale {
    display: flex;
    align-items: center;
    gap: 6px;
    min-height: 24px;
    margin: 6px 0 -4px;
    padding-left: 10px;
    font-size: 12px;
    color: var(--warning);
  }
  .stale span {
    min-width: 0;
    color: var(--text-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .stale button {
    flex-shrink: 0;
    height: 24px;
    padding: 0 6px;
    border-radius: 6px;
    color: var(--accent-text);
    font-weight: 500;
  }
  .stale button:hover:not(:disabled) {
    background: var(--bg-hover);
  }
  .filters {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 8px;
  }
  .fchip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 24px;
    padding: 0 9px;
    border-radius: 6px;
    font-size: 12px;
    font-weight: 500;
    color: var(--text-2);
    box-shadow: inset 0 0 0 1px var(--separator);
    transition: background-color var(--motion-leave);
  }
  .fchip:hover {
    background: var(--bg-hover);
  }
  .fchip.on {
    background: var(--accent-soft);
    color: var(--accent-on-soft);
    box-shadow: none;
  }
  .cdot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--c);
  }
  .n {
    font-variant-numeric: tabular-nums;
    opacity: 0.8;
  }
  .scroller {
    flex: 1;
    overflow-y: auto;
    padding: 0 6px;
    contain: strict;
  }
  .scroller:focus-visible {
    outline-offset: -2px;
  }
  .item {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    height: 34px;
    padding: 0 10px 0 4px;
    border-radius: 8px;
    text-align: left;
    color: var(--text-2);
    transition: background-color var(--motion-leave);
  }
  /* who and when, and under them what about */
  .item.roomy {
    display: grid;
    grid-template: 18px 18px / 12px minmax(0, 1fr) auto auto;
    align-content: center;
    gap: 2px 8px;
    height: 54px;
  }
  .item.roomy .subject {
    grid-area: 2 / 2 / auto / -1;
  }
  .preview {
    margin-left: 8px;
    color: var(--text-3);
    font-weight: 400;
  }
  .item:hover {
    background: var(--bg-hover);
  }
  .item:focus-visible {
    outline-offset: -2px;
  }
  .item.selected,
  .item.menu-target {
    background: var(--bg-selected-muted);
    transition-duration: 0s;
  }
  .gutter {
    flex: none;
    width: 12px;
    display: grid;
    place-items: center;
  }
  .dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--accent);
  }
  .answered {
    display: flex;
    color: var(--text-3);
  }
  .from {
    flex: 0 0 30%;
    min-width: 0;
    color: var(--text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .subject {
    flex: 1;
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .unread .from,
  .unread .subject {
    color: var(--text);
    font-weight: 600;
  }
  .marks {
    flex: none;
    display: flex;
    align-items: center;
    gap: 5px;
    color: var(--text-2);
  }
  .marks > span {
    display: flex;
  }
  .flag {
    color: var(--flag);
  }
  .tag {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--c);
  }
  .acct {
    width: 6px;
    height: 6px;
    border-radius: 50%;
  }
  .date {
    flex: none;
    min-width: 44px;
    text-align: right;
    font-size: 12px;
    color: var(--text-2);
    font-variant-numeric: tabular-nums;
  }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    padding: 64px 24px;
    text-align: center;
    color: var(--text-2);
  }
  .empty .why {
    white-space: pre-line;
    overflow-wrap: anywhere;
  }
  .empty .btn {
    margin-top: 10px;
  }
  .empty b {
    font-size: 14px;
    color: var(--text);
    font-weight: 600;
  }
  .loading {
    display: grid;
    place-items: center;
    padding: 20px;
  }
  .sentinel {
    height: 1px;
  }
</style>
