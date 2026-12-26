<script lang="ts">
  import { onMount } from "svelte";
  import { app } from "#lib/state.svelte.js";
  import { api, errorText, type Person } from "#lib/api.js";
  import { cal, eventDay, relativeTime, timeRange } from "#lib/calendar.svelte.js";
  import { layer } from "#lib/dialog.js";
  import { inkOn } from "#lib/ink.js";
  import { hostOf, labelsOf, linkify, mapsUrl, meetingLink, richText, safeHref, type Seg } from "#lib/richtext.js";
  import Icon from "./Icon.svelte";
  import RichText from "./RichText.svelte";
  import { t, tn } from "#lib/i18n/index.js";

  // when closing (Edit, Delete, write to…) the selection becomes null before
  // the popover disappears: the last one is kept, so derived values stay valid
  let last = cal.selected!;
  let sel = $derived.by(() => (last = cal.selected ?? last));
  let ev = $derived(sel.ev);
  let calendar = $derived(cal.calendar(ev.calendar));
  let readOnly = $derived(calendar?.readOnly ?? true);
  let account = $derived(app.account(ev.account));

  let el = $state<HTMLElement>();
  let left = $state(0);
  let top = $state(0);

  // next to the clicked point, always inside the window: also when it grows (the guests, the question about a series)
  function place() {
    if (!el) return;
    const { offsetWidth: width, offsetHeight: height } = el;
    const right = sel.x + 12;
    left = right + width > window.innerWidth - 10 ? Math.max(10, sel.x - width - 12) : right;
    top = Math.max(10, Math.min(sel.y - 20, window.innerHeight - height - 10));
  }
  $effect(() => {
    place();
    const sizes = new ResizeObserver(place);
    sizes.observe(el!);
    window.addEventListener("resize", place);
    return () => {
      sizes.disconnect();
      window.removeEventListener("resize", place);
    };
  });

  onMount(() => {
    const close = (e: PointerEvent) => {
      if (e.target instanceof Element && (e.target.closest(".popover") || e.target.closest(".chip, .block"))) return;
      cal.selected = null;
    };
    window.addEventListener("pointerdown", close, true);
    return () => window.removeEventListener("pointerdown", close, true);
  });

  let join = $derived(meetingLink(ev));
  let placeSegs = $derived(linkify(ev.location ?? ""));
  let placeIsText = $derived(!!ev.location && !placeSegs.some((p) => p.href));
  let notes = $derived(richText(ev.notes));
  let pageUrl = $derived(ev.url ? (safeHref(ev.url) ?? null) : null);
  let page = $derived(pageUrl && pageUrl !== join && !notes.some((n) => n.href === pageUrl) ? pageUrl : null);
  // the "in 10 min" hint stays up to date while the popover is open
  let now = $state(Date.now());
  onMount(() => {
    const timer = setInterval(() => (now = Date.now()), 30_000);
    return () => clearInterval(timer);
  });
  let when = $derived(relativeTime(ev, now));
  let showPeople = $state(false);
  let cancelChoice = $state<HTMLButtonElement>();
  $effect(() => {
    if (cal.choosing) cancelChoice?.focus();
    else if (document.activeElement === document.body) el?.focus();
  });

  /** Link from the notes or the location: same confirmation as links in emails. */
  function open(seg: Seg, all: Seg[]) {
    if (!seg.href) return;
    if (seg.href.startsWith("mailto:")) return write(seg.href.slice(7));
    app.requestOpenLink(seg.href, labelsOf(all));
  }
  function openJoin() {
    if (join) app.requestOpenLink(join, new Map());
  }
  function openMap() {
    // address built here (fixed domain): no confirmation
    if (ev.location) api.openLink(mapsUrl(ev.location)).catch((e) => app.notify(errorText(e), "error"));
  }
  /** Recipient only: any `?cc=`/`?body=` of a mailto are ignored. */
  function write(email: string) {
    let to = email.split("?")[0];
    try {
      to = decodeURIComponent(to);
    } catch {
      // invalid %-encoding: used as it is
    }
    cal.selected = null;
    app.compose({ account: ev.account, to });
  }

  const STATUS: Record<string, string> = {
    get accepted() { return t("Yes"); },
    get declined() { return t("No"); },
    get tentative() { return t("Maybe"); },
    get pending() { return t("Waiting"); },
  };
  let people = $derived.by(() => {
    const org = ev.organizer?.email?.toLowerCase();
    // the organizer already appears above
    return ev.attendees.filter((p) => !org || p.email?.toLowerCase() !== org);
  });
  let tally = $derived.by(() => {
    const c = { accepted: 0, declined: 0, tentative: 0, pending: 0 };
    for (const p of people) c[p.status ?? "pending"]++;
    return [
      c.accepted && t("{0} yes", c.accepted),
      c.tentative && t("{0} maybe", c.tentative),
      c.declined && t("{0} no", c.declined),
      c.pending && t("{0} waiting", c.pending),
    ]
      .filter(Boolean)
      .join(", ");
  });
  const label = (p: Person) => p.name || p.email || "";

  let day = $derived(eventDay(ev));
</script>

<!-- takes the focus: Enter edits, Delete deletes (App.svelte), Esc goes back to the event -->
<div class="popover" bind:this={el} use:layer style:left="{left}px" style:top="{top}px" style:--c={cal.colorOf(ev.calendar)} style:--ink={inkOn(cal.colorOf(ev.calendar))} role="dialog" aria-label={ev.title}>
  <div class="head">
    <span class="key"></span>
    <h2>{ev.title}</h2>
  </div>

  {#if join}
    <button class="join" onclick={openJoin} title={join}>
      <Icon name="video" size={16} />
      <span class="join-text"><b>{t("Join")}</b><small>{hostOf(join)}</small></span>
    </button>
  {/if}

  <div class="row">
    <Icon name="clock" size={14} />
    <span>
      <span class="day">{day}</span><br />
      <span class="hours">{timeRange(ev)}{#if when}<span class="rel" class:live={when.live}>{when.text}</span>{/if}</span>
    </span>
  </div>
  {#if ev.recurring}<div class="row muted"><Icon name="repeat" size={14} /><span>{t("Recurring event")}</span></div>{/if}
  {#if ev.location}
    <div class="row">
      <Icon name="pin" size={14} />
      {#if placeIsText}
        <span class="sel">
          {ev.location}
          <button class="linkish" onclick={openMap} title={t("Search for this place in Google Maps")}>{t("Map")}</button>
        </span>
      {:else}
        <span class="sel"><RichText segs={placeSegs} onopen={(s) => open(s, placeSegs)} /></span>
      {/if}
    </div>
  {/if}
  {#if page}
    <div class="row">
      <Icon name="link" size={14} />
      <span class="sel"><RichText segs={[{ text: page, href: page }]} onopen={(s) => open(s, [])} /></span>
    </div>
  {/if}
  <div class="row muted">
    <Icon name="calendar" size={14} />
    <span>{calendar?.name ?? t("Calendar")}{account ? ` · ${account.name || account.email}` : ""}{readOnly ? ` · ${t("read-only")}` : ""}</span>
  </div>

  {#if ev.organizer || people.length}
    <div class="row">
      <Icon name="people" size={14} />
      <span class="people">
        {#if ev.organizer}
          <span>{t("Organizer")}
            {#if ev.organizer.email}<button class="linkish" onclick={() => write(ev.organizer!.email!)} title={ev.organizer.email}>{label(ev.organizer)}</button>{:else}{label(ev.organizer)}{/if}
          </span>
        {/if}
        {#if people.length}
          <button class="linkish tally" onclick={() => (showPeople = !showPeople)} aria-expanded={showPeople}>
            {tn("{0} guest", "{0} guests", people.length)}{tally ? ` · ${tally}` : ""}
          </button>
          {#if showPeople}
            <ul>
              {#each people as p, i (i)}
                <li>
                  <span class="dot {p.status ?? 'pending'}" title={STATUS[p.status ?? "pending"]}></span>
                  {#if p.email}<button class="linkish" onclick={() => write(p.email!)} title={p.email}>{label(p)}</button>{:else}{label(p)}{/if}
                  <span class="st">{STATUS[p.status ?? "pending"]}</span>
                </li>
              {/each}
            </ul>
          {/if}
        {/if}
      </span>
    </div>
  {/if}

  {#if notes.length}<div class="notes sel"><RichText segs={notes} onopen={(s) => open(s, notes)} /></div>{/if}

  {#if !readOnly}
    <div class="actions">
      {#if cal.choosing}
        <p class="ask" role="alert">{t("Delete only this event or the whole series?")}</p>
        <button class="btn danger" onclick={() => cal.remove(ev, true)}>{t("Only this one")}</button>
        <button class="btn danger" onclick={() => cal.remove(ev, false)}>{t("Whole series")}</button>
        <button class="btn cancel" bind:this={cancelChoice} onclick={() => (cal.choosing = false)}>{t("Cancel")}</button>
      {:else}
        <button class="btn danger" onclick={() => (ev.recurring ? (cal.choosing = true) : cal.askRemove(ev))}>
          <Icon name="trash" size={13} /> {t("Delete")}
        </button>
        <span class="spacer"></span>
        <button class="btn" class:primary={!join} onclick={() => cal.edit(ev)}>{t("Edit")}</button>
      {/if}
    </div>
  {/if}
</div>

<style>
  .popover {
    position: fixed;
    z-index: 60;
    width: 300px;
    max-height: calc(100vh - 20px);
    overflow-y: auto;
    padding: 14px 14px 12px;
    border-radius: 11px;
    background: var(--bg-elevated);
    box-shadow: var(--shadow-sheet);
    animation: var(--enter-pop);
  }
  .head {
    display: flex;
    gap: 9px;
    align-items: stretch;
    margin-bottom: 10px;
  }
  /* the calendar's color, as the box next to its name in the sidebar */
  .key {
    width: 12px;
    height: 12px;
    margin-top: 4px;
    border-radius: 4px;
    background: var(--c);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--c) 60%, var(--text));
    flex-shrink: 0;
  }
  h2 {
    margin: 0;
    font-size: 15px;
    font-weight: 600;
    line-height: 1.3;
    overflow-wrap: anywhere;
    user-select: text;
    -webkit-user-select: text;
  }
  .row {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    font-size: 12px;
    margin: 6px 0;
    color: var(--text);
  }
  .row :global(svg) {
    flex-shrink: 0;
    margin-top: 1px;
    color: var(--text-3);
  }
  .day {
    font-weight: 500;
  }
  .muted {
    color: var(--text-2);
  }
  .sel {
    user-select: text;
    -webkit-user-select: text;
    overflow-wrap: anywhere;
  }
  .notes {
    margin-top: 10px;
    padding-top: 10px;
    border-top: 0.5px solid var(--separator);
    font-size: 12px;
    white-space: pre-wrap;
    max-height: 200px;
    overflow-y: auto;
  }
  .ask {
    flex: 1 0 100%;
    margin: 0;
    font-weight: 500;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 12px;
  }
  /* the three choices stay on one row in Italian too */
  .ask ~ .btn {
    padding-inline: 8px;
  }
  .ask ~ .cancel {
    margin-left: auto;
  }
  .join {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    margin: 0 0 10px;
    padding: 8px 12px;
    border: 0;
    border-radius: 8px;
    background: var(--accent);
    color: var(--accent-fg);
    text-align: left;
    cursor: pointer;
  }
  .join:hover {
    filter: brightness(1.08);
  }
  .join-text {
    display: flex;
    flex-direction: column;
    line-height: 1.25;
    min-width: 0;
  }
  .join-text b {
    font-size: 13px;
  }
  .join-text small {
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .hours {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 6px;
  }
  .rel {
    padding: 0 6px;
    border-radius: 4px;
    font-size: 12px;
    background: var(--bg-selected-muted);
    color: var(--text-2);
  }
  .rel.live {
    background: color-mix(in srgb, var(--c) 18%, transparent);
    color: var(--text);
    font-weight: 600;
  }
  .linkish {
    border: 0;
    padding: 0;
    background: none;
    color: var(--accent-text);
    font: inherit;
    cursor: pointer;
    text-align: left;
  }
  .people .linkish {
    min-height: 24px;
  }
  .linkish:hover {
    text-decoration: underline;
  }
  .row .linkish:not(.tally) {
    margin-left: 4px;
  }
  /* lines of 24 px, easy to hit; the first one stays level with the icon */
  .people {
    display: flex;
    flex-direction: column;
    margin-top: -3px;
    min-width: 0;
  }
  .people > span {
    display: flex;
    align-items: center;
    gap: 4px;
    min-height: 24px;
  }
  .people .linkish:not(.tally) {
    margin-left: 0;
  }
  .people ul {
    list-style: none;
    margin: 0;
    padding: 0;
    max-height: 160px;
    overflow-y: auto;
  }
  .people li {
    display: flex;
    align-items: center;
    gap: 7px;
  }
  .people li .linkish {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
  }
  .st {
    margin-left: auto;
    font-size: 12px;
    color: var(--text-2);
    flex-shrink: 0;
  }
  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    flex-shrink: 0;
    background: var(--text-3);
  }
  .dot.accepted {
    background: var(--success);
  }
  .dot.declined {
    background: var(--danger);
  }
  .dot.tentative {
    background: var(--warning);
  }
  .spacer {
    flex: 1;
  }
</style>
