<script lang="ts">
  import { onMount, tick } from "svelte";
  import { app } from "#lib/state.svelte.js";
  import { api, errorText, type Person } from "#lib/api.js";
  import { cal, relativeTime, timeRange } from "#lib/calendar.svelte.js";
  import { hostOf, labelsOf, linkify, mapsUrl, meetingLink, richText, safeHref, type Seg } from "#lib/richtext.js";
  import Icon from "./Icon.svelte";
  import RichText from "./RichText.svelte";
  import { locale, t, tn } from "#lib/i18n/index.js";

  // when closing (Edit, Delete, write to…) the selection becomes null before
  // the popover disappears: the last one is kept, so derived values stay valid
  let last = cal.selected!;
  let sel = $derived.by(() => (last = cal.selected ?? last));
  let ev = $derived(sel.ev);
  let calendar = $derived(cal.calendar(ev.calendar));
  let readOnly = $derived(calendar?.readOnly ?? true);
  let account = $derived(app.account(ev.account));
  let confirmSeries = $state(false);

  let el = $state<HTMLElement>();
  let left = $state(0);
  let top = $state(0);

  // next to the clicked point, always inside the window
  async function place() {
    left = sel.x + 12;
    top = sel.y - 20;
    await tick();
    if (!el) return;
    const r = el.getBoundingClientRect();
    if (left + r.width > window.innerWidth - 10) left = Math.max(10, sel.x - r.width - 12);
    if (top + r.height > window.innerHeight - 10) top = Math.max(10, window.innerHeight - r.height - 10);
    top = Math.max(10, top);
  }
  $effect(() => {
    void sel;
    confirmSeries = false;
    place();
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

  let day = $derived(
    new Date(ev.start).toLocaleDateString(locale, { weekday: "long", day: "numeric", month: "long", year: "numeric" }),
  );
</script>

<div class="popover" bind:this={el} style:left="{left}px" style:top="{top}px" style:--c={cal.colorOf(ev.calendar)} role="dialog" aria-label={ev.title}>
  <div class="head">
    <span class="bar"></span>
    <h3>{ev.title}</h3>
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
      <span class="day">{day}</span><br />{timeRange(ev)}
      {#if when}<span class="rel" class:live={when.live}>{when.text}</span>{/if}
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
      {#if confirmSeries}
        <button class="btn danger" onclick={() => cal.remove(ev, true)}>{t("Only this one")}</button>
        <button class="btn danger" onclick={() => cal.remove(ev, false)}>{t("Whole series")}</button>
        <span class="spacer"></span>
        <button class="btn" onclick={() => (confirmSeries = false)}>{t("Cancel")}</button>
      {:else}
        <button class="btn danger" onclick={() => (ev.recurring ? (confirmSeries = true) : cal.remove(ev, false))}>
          <Icon name="trash" size={13} /> {t("Delete")}
        </button>
        <span class="spacer"></span>
        <button class="btn primary" onclick={() => cal.edit(ev)}>{t("Edit")}</button>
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
    animation: pop 0.14s ease-out;
  }
  @keyframes pop {
    from {
      transform: scale(0.97);
      opacity: 0;
    }
  }
  .head {
    display: flex;
    gap: 9px;
    align-items: stretch;
    margin-bottom: 10px;
  }
  .bar {
    width: 4px;
    border-radius: 2px;
    background: var(--c);
    flex-shrink: 0;
  }
  h3 {
    margin: 0;
    font-size: 15px;
    font-weight: 700;
    line-height: 1.3;
    overflow-wrap: anywhere;
    user-select: text;
    -webkit-user-select: text;
  }
  .row {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    font-size: 12.5px;
    margin: 6px 0;
    color: var(--text);
  }
  .row :global(svg) {
    flex-shrink: 0;
    margin-top: 1px;
    color: var(--text-3);
  }
  .day {
    text-transform: capitalize;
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
    font-size: 12.5px;
    white-space: pre-wrap;
    max-height: 200px;
    overflow-y: auto;
  }
  .actions {
    display: flex;
    gap: 6px;
    margin-top: 12px;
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
    color: #fff;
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
    font-size: 11px;
    opacity: 0.85;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .rel {
    display: inline-block;
    margin-left: 6px;
    padding: 0 6px;
    border-radius: 4px;
    font-size: 11px;
    background: var(--fill, rgba(127, 127, 127, 0.12));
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
    color: var(--accent);
    font: inherit;
    cursor: pointer;
    text-align: left;
  }
  .linkish:hover {
    text-decoration: underline;
  }
  .row .linkish:not(.tally) {
    margin-left: 4px;
  }
  .people {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }
  .people .linkish:not(.tally) {
    margin-left: 0;
  }
  .people ul {
    list-style: none;
    margin: 4px 0 0;
    padding: 0;
    max-height: 160px;
    overflow-y: auto;
  }
  .people li {
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 2px 0;
  }
  .people li .linkish {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
  }
  .st {
    margin-left: auto;
    font-size: 11px;
    color: var(--text-3);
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
    background: #34c759;
  }
  .dot.declined {
    background: var(--danger);
  }
  .dot.tentative {
    background: #ff9500;
  }
  .spacer {
    flex: 1;
  }
  .btn.danger {
    color: var(--danger);
  }
</style>
