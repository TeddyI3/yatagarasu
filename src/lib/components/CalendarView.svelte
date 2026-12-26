<script lang="ts">
  import { onMount, tick } from "svelte";
  import { app } from "#lib/state.svelte.js";
  import type { CalEvent } from "#lib/api.js";
  import { addDays, cal, hm, sameDay, timeRange, type CalView } from "#lib/calendar.svelte.js";
  import { inkOn } from "#lib/ink.js";
  import { meetingOf } from "#lib/richtext.js";
  import Icon from "./Icon.svelte";
  import ContextMenu, { type MenuItem } from "./ContextMenu.svelte";
  import EventPopover from "./EventPopover.svelte";
  import { locale, t, tn } from "#lib/i18n/index.js";

  /** height of one hour in the week/day grid */
  const HOUR = 48;
  /** short weekday names from Monday (1 January 2024 was a Monday) */
  const WEEKDAYS = Array.from({ length: 7 }, (_, i) => new Date(2024, 0, 1 + i).toLocaleDateString(locale, { weekday: "short" }));
  /** month view: rows of events that fit under the day number */
  let gridHeight = $state(0);
  let fit = $derived(gridHeight ? Math.max(1, Math.floor((gridHeight / 6 - 30) / 20)) : 4);
  const fullDay = (d: Date) => d.toLocaleDateString(locale, { weekday: "long", day: "numeric", month: "long", year: "numeric" });

  let now = $state(new Date());
  onMount(() => {
    cal.load();
    const t = setInterval(() => (now = new Date()), 60_000);
    return () => clearInterval(t);
  });

  let days = $derived.by(() => {
    const { from, to } = cal.range;
    const out: Date[] = [];
    for (let d = from; d < to; d = addDays(d, 1)) out.push(d);
    return out;
  });

  /** events that touch day `d` */
  function onDay(d: Date, list: CalEvent[]) {
    const s = d.getTime();
    const e = addDays(d, 1).getTime();
    return list.filter((ev) => ev.start < e && (ev.end > s || (ev.end === ev.start && ev.start >= s)));
  }
  const allDayFirst = (a: CalEvent, b: CalEvent) => Number(b.allDay) - Number(a.allDay) || a.start - b.start || b.end - a.end;

  // ---------- time grid ----------

  interface Placed {
    ev: CalEvent;
    top: number;
    height: number;
    /** indentation level (events started inside a longer event) */
    indent: number;
    col: number;
    cols: number;
    /** title lines that fit in the block */
    lines: number;
    /** there is room for time and location */
    roomy: boolean;
    /** narrow block: title only, wrapping between words */
    narrow: boolean;
  }

  /** width of a day column (to choose what to show in narrow blocks) */
  let hoursWidth = $state(0);
  let colWidth = $derived(hoursWidth ? (hoursWidth - 56) / Math.max(1, days.length) : 150);

  /** starts within this interval: events side by side; further apart: overlapped with an indent */
  const NEAR = 45 * 60_000;
  const LINE = 14;

  /**
   * Timed events of a day, as in Apple and Google calendars: those starting
   * together sit side by side, those starting later inside a long event
   * overlap it with a small indent, so the titles stay readable.
   */
  function layout(d: Date, list: CalEvent[]): Placed[] {
    const ds = d.getTime();
    const de = addDays(d, 1).getTime();
    type Group = { indent: number; members: Item[] };
    type Item = { ev: CalEvent; s: number; e: number; group: Group };
    const items = onDay(d, list)
      .filter((ev) => !ev.allDay)
      .map((ev) => {
        const s = Math.max(ev.start, ds);
        const e = Math.min(Math.max(ev.end, s + 20 * 60_000), de);
        return { ev, s, e } as Item;
      })
      .sort((a, b) => a.s - b.s || b.e - a.e);
    const placed: Item[] = [];
    for (const it of items) {
      const over = placed.filter((p) => p.s < it.e && it.s < p.e);
      const near = over.find((p) => it.s - p.s < NEAR && p.group.members.every((m) => it.s - m.s < NEAR));
      if (near) {
        it.group = near.group;
        near.group.members.push(it);
      } else {
        it.group = { indent: over.length ? Math.max(...over.map((p) => p.group.indent)) + 1 : 0, members: [it] };
      }
      placed.push(it);
    }
    return placed.map((it) => {
      const s = new Date(it.s);
      const minutes = s.getHours() * 60 + s.getMinutes();
      const height = Math.max(((it.e - it.s) / 3_600_000) * HOUR, 18);
      const roomy = height >= 36;
      const indentPx = it.group.indent * Math.max(14, colWidth * 0.07);
      const narrow = (colWidth - indentPx) / it.group.members.length < 64;
      const free = height - 6 - (narrow ? 0 : LINE);
      return {
        ev: it.ev,
        top: (minutes / 60) * HOUR,
        height,
        indent: it.group.indent,
        col: it.group.members.indexOf(it),
        cols: it.group.members.length,
        lines: roomy ? Math.max(1, Math.floor(free / LINE)) : 1,
        roomy,
        narrow,
      };
    });
  }

  /** "Title · 10:00–11:00 · Location" for the hover tooltip */
  const tip = (ev: CalEvent) => [ev.title, timeRange(ev), ev.location].filter(Boolean).join("\n");

  let scroller = $state<HTMLElement>();
  // when the time view opens: start from 7 (or from an hour before now)
  $effect(() => {
    void cal.view;
    if (cal.view === "month") return;
    tick().then(() => {
      if (!scroller) return;
      const showsToday = days.some((d) => sameDay(d, new Date()));
      const h = showsToday ? Math.max(0, new Date().getHours() - 1) : 7;
      // a little above the hour: its label is centred on the line, and would be cut in half
      scroller.scrollTop = Math.max(0, h * HOUR - 10);
    });
  });

  /** double click on the grid: new event at that time (nearest half hour) */
  function createAt(d: Date, e: MouseEvent) {
    const y = e.offsetY;
    const minutes = Math.max(0, Math.min(23 * 60 + 30, Math.round(((y / HOUR) * 60) / 30) * 30));
    cal.newEvent(new Date(d.getFullYear(), d.getMonth(), d.getDate(), 0, minutes));
  }

  // ---------- details and menu ----------

  function open(ev: CalEvent, e: MouseEvent) {
    e.stopPropagation();
    cal.open(ev, e.clientX, e.clientY);
  }

  let menu = $state<{ x: number; y: number; ev: CalEvent } | null>(null);
  function onMenu(ev: CalEvent, e: MouseEvent) {
    e.preventDefault();
    e.stopPropagation();
    cal.selected = null;
    menu = { x: e.clientX, y: e.clientY, ev };
  }
  function menuItems({ ev, x, y }: { ev: CalEvent; x: number; y: number }): MenuItem[] {
    const ro = !cal.canEdit(ev);
    const items: MenuItem[] = [
      { label: t("Open"), icon: "calendar", action: () => cal.open(ev, x, y) },
      { label: t("Edit…"), icon: "compose", disabled: ro, action: () => cal.edit(ev) },
      "sep",
    ];
    if (ev.recurring) {
      items.push(
        { label: t("Delete only this one"), icon: "trash", danger: true, disabled: ro, action: () => cal.askRemove(ev, true) },
        { label: t("Delete the whole series"), icon: "trash", danger: true, disabled: ro, action: () => cal.askRemove(ev) },
      );
    } else {
      items.push({ label: t("Delete"), icon: "trash", hint: t("Del"), danger: true, disabled: ro, action: () => cal.askRemove(ev) });
    }
    return items;
  }

  const views: [CalView, string][] = [
    ["day", t("Day")],
    ["week", t("Week")],
    ["month", t("Month")],
  ];
</script>

<section class="calendar">
  <header>
    <h1>{cal.title}</h1>
    {#if cal.loading}<div class="spinner"></div>{/if}
    <div class="spacer"></div>
    <div class="nav">
      <button class="tb-btn" title={t("Previous (←)")} aria-label={t("Previous")} onclick={() => cal.go(-1)}><Icon name="chevronLeft" size={16} /></button>
      <button class="btn today" title={app.tip(t("Today (T)"))} onclick={() => cal.today()}>{t("Today")}</button>
      <button class="tb-btn" title={t("Next (→)")} aria-label={t("Next")} onclick={() => cal.go(1)}><Icon name="chevronRight" size={16} /></button>
    </div>
    <div class="seg" role="group" aria-label={t("View")}>
      {#each views as [v, label]}
        <button aria-pressed={cal.view === v} class:on={cal.view === v} title="{label} ({label[0]})" onclick={() => cal.setView(v)}>{label}</button>
      {/each}
    </div>
    <button class="tb-btn" title={t("Refresh")} aria-label={t("Refresh")} onclick={() => cal.load(true)}><Icon name="refresh" size={16} /></button>
    <button class="tb-btn" title={t("New event (Ctrl+N)")} aria-label={t("New event")} onclick={() => cal.newEvent()}><Icon name="plus" size={18} /></button>
  </header>

  {#if cal.view === "month"}
    <div class="month">
      <div class="wk-head">
        {#each WEEKDAYS as w}<div>{w}</div>{/each}
      </div>
      <div class="grid" bind:clientHeight={gridHeight}>
        {#each days as d (d.getTime())}
          {@const list = onDay(d, cal.visible).sort(allDayFirst)}
          {@const other = d.getMonth() !== cal.cursor.getMonth()}
          {@const shown = list.length > fit ? fit - 1 : fit}
          <div
            class="cell"
            class:other
            class:weekend={d.getDay() === 0 || d.getDay() === 6}
            role="group"
            aria-label={fullDay(d)}
            ondblclick={() => cal.newEvent(new Date(d.getFullYear(), d.getMonth(), d.getDate(), 9))}
          >
            <button class="num" class:today={sameDay(d, now)} onclick={() => cal.goto(d, "day")} title={t("Open the day")}>
              {d.getDate() === 1 ? d.toLocaleDateString(locale, { day: "numeric", month: "short" }) : d.getDate()}
            </button>
            {#each list.slice(0, shown) as ev (ev.id)}
              <button
                class="chip"
                class:allday={ev.allDay}
                class:past={ev.end <= now.getTime()}
                class:active={cal.selected?.ev.id === ev.id}
                style:--c={cal.colorOf(ev.calendar)}
                style:--ink={inkOn(cal.colorOf(ev.calendar))}
                onclick={(e) => open(ev, e)}
                ondblclick={(e) => e.stopPropagation()}
                oncontextmenu={(e) => onMenu(ev, e)}
                title={tip(ev)}
              >
                {#if !ev.allDay}<span class="dot"></span><span class="t">{hm(new Date(Math.max(ev.start, d.getTime())))}</span>{/if}
                <span class="lbl">{ev.title}</span>
              </button>
            {/each}
            {#if list.length > shown}
              <button class="more" onclick={() => cal.goto(d, "day")}>{shown ? t("+{0} more", list.length - shown) : tn("{0} event", "{0} events", list.length)}</button>
            {/if}
          </div>
        {/each}
      </div>
    </div>
  {:else}
    <div class="timed" style:--cols={days.length}>
      <div class="col-head">
        <div class="gutter"></div>
        {#each days as d (d.getTime())}
          <button class="day-head" class:today={sameDay(d, now)} onclick={() => cal.goto(d, "day")}>
            <span class="wd">{d.toLocaleDateString(locale, { weekday: "short" })}</span>
            <span class="dn">{d.getDate()}</span>
          </button>
        {/each}
      </div>
      <div class="allday-row">
        <div class="gutter label">{t("all day")}</div>
        {#each days as d (d.getTime())}
          <div class="allday-col" role="group" aria-label={`${fullDay(d)}, ${t("all day")}`} ondblclick={() => cal.newEvent(d, true)}>
            {#each onDay(d, cal.visible).filter((e) => e.allDay) as ev (ev.id)}
              <button
                class="chip allday"
                class:past={ev.end <= now.getTime()}
                class:active={cal.selected?.ev.id === ev.id}
                style:--c={cal.colorOf(ev.calendar)}
                style:--ink={inkOn(cal.colorOf(ev.calendar))}
                onclick={(e) => open(ev, e)}
                ondblclick={(e) => e.stopPropagation()}
                oncontextmenu={(e) => onMenu(ev, e)}
                title={tip(ev)}
              >
                <span class="lbl">{ev.title}</span>
              </button>
            {/each}
          </div>
        {/each}
      </div>
      <!-- a stop for Tab: with no events there is nothing else to scroll the hours from -->
      <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
      <div class="hours" bind:this={scroller} bind:clientWidth={hoursWidth} role="group" aria-label={cal.title} tabindex="0">
        <div class="hours-inner" style:height="{24 * HOUR}px">
          <div class="gutter">
            {#each Array(24) as _, h}
              <div class="hour-label" style:top="{h * HOUR}px">{h === 0 ? "" : `${String(h).padStart(2, "0")}:00`}</div>
            {/each}
          </div>
          {#each days as d (d.getTime())}
            <div class="day-col" class:today={sameDay(d, now)} role="group" aria-label={fullDay(d)} ondblclick={(e) => createAt(d, e)}>
              {#each layout(d, cal.visible) as p (p.ev.id)}
                {@const left = `${p.indent} * var(--indent)`}
                {@const join = meetingOf(p.ev)}
                <button
                  class="block"
                  class:short={!p.roomy}
                  class:narrow={p.narrow}
                  class:past={p.ev.end <= now.getTime()}
                  class:active={cal.selected?.ev.id === p.ev.id}
                  style:--c={cal.colorOf(p.ev.calendar)}
                  style:--ink={inkOn(cal.colorOf(p.ev.calendar))}
                  style:--lines={p.lines}
                  style:top="{p.top}px"
                  style:height="{p.height - 2}px"
                  style:left="calc({left} + (100% - {left}) * {p.col / p.cols} + 1px)"
                  style:width="calc((100% - {left}) / {p.cols} - 3px)"
                  onclick={(e) => open(p.ev, e)}
                  ondblclick={(e) => e.stopPropagation()}
                  oncontextmenu={(e) => onMenu(p.ev, e)}
                  title={tip(p.ev)}
                >
                  {#if p.roomy}
                    <span class="b-title">{#if join}<span class="b-icon"><Icon name="video" size={11} stroke={2} /></span>{/if}{p.ev.title}</span>
                    {#if !p.narrow}
                      <span class="b-time">{hm(new Date(p.ev.start))} – {hm(new Date(p.ev.end))}</span>
                      {#if p.ev.location && p.height >= (p.lines + 2) * LINE + 6}<span class="b-time">{p.ev.location}</span>{/if}
                    {/if}
                  {:else}
                    <span class="b-title one">{#if join}<span class="b-icon"><Icon name="video" size={11} stroke={2} /></span>{/if}{p.ev.title}</span>
                    {#if !p.narrow}<span class="b-time">{hm(new Date(p.ev.start))}</span>{/if}
                  {/if}
                </button>
              {/each}
              {#if sameDay(d, now)}
                <div class="now" style:top="{((now.getHours() * 60 + now.getMinutes()) / 60) * HOUR}px"></div>
              {/if}
            </div>
          {/each}
        </div>
      </div>
    </div>
  {/if}
</section>

{#key cal.selected}
  {#if cal.selected}<EventPopover />{/if}
{/key}
{#if menu}
  <ContextMenu x={menu.x} y={menu.y} items={menuItems(menu)} onclose={() => (menu = null)} />
{/if}

<style>
  .calendar {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-width: 0;
    background: var(--bg);
  }
  header {
    height: 52px;
    flex-shrink: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 12px 0 18px;
    border-bottom: 0.5px solid var(--separator);
  }
  h1 {
    margin: 0;
    font-size: 17px;
    font-weight: 600;
    letter-spacing: -0.015em;
    white-space: nowrap;
  }
  /* first letter only: Italian writes months and days in lower case */
  h1::first-letter,
  .wk-head div::first-letter,
  .wd::first-letter {
    text-transform: uppercase;
  }
  .spacer {
    flex: 1;
  }
  .nav {
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .btn.today {
    height: 24px;
    padding: 0 10px;
    font-size: 12px;
  }
  .seg {
    display: flex;
    padding: 2px;
    border-radius: 8px;
    background: var(--bg-input);
  }
  .seg button {
    height: 22px;
    padding: 0 11px;
    border-radius: 6px;
    font-size: 12px;
    font-weight: 500;
    color: var(--text-2);
  }
  .seg button:hover:not(.on) {
    color: var(--text);
  }
  .seg button.on {
    background: var(--bg-elevated);
    color: var(--text);
    box-shadow: 0 0 0 1px var(--separator);
  }

  /* ----- month ----- */
  .month {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  .wk-head {
    display: grid;
    grid-template-columns: repeat(7, 1fr);
    border-bottom: 0.5px solid var(--separator);
  }
  .wk-head div {
    padding: 6px 10px;
    font-size: 12px;
    font-weight: 500;
    color: var(--text-2);
    text-align: right;
  }
  .grid {
    flex: 1;
    display: grid;
    grid-template-columns: repeat(7, 1fr);
    grid-template-rows: repeat(6, 1fr);
    min-height: 0;
  }
  .cell {
    border-right: 0.5px solid var(--separator);
    border-bottom: 0.5px solid var(--separator);
    padding: 3px 4px;
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-height: 0;
    min-width: 0;
    overflow: hidden;
  }
  .cell:nth-child(7n) {
    border-right: 0;
  }
  .cell.weekend {
    background: color-mix(in srgb, var(--bg-input) 45%, transparent);
  }
  .cell.other .num {
    color: var(--text-3);
  }
  .num {
    align-self: flex-end;
    min-width: 22px;
    height: 22px;
    padding: 0 6px;
    border-radius: 11px;
    font-size: 12px;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
  }
  .num:hover {
    background: var(--bg-hover);
  }
  .num.today {
    background: var(--accent);
    color: var(--accent-fg);
    font-weight: 700;
  }
  .chip {
    display: flex;
    align-items: center;
    gap: 4px;
    width: 100%;
    min-width: 0;
    height: 19px;
    padding: 0 5px;
    border-radius: 4px;
    font-size: 12px;
    text-align: left;
    flex-shrink: 0;
  }
  .chip:hover {
    background: var(--bg-hover);
  }
  /* the calendar's colour is a tint and a mark, never the text: any colour a
     server sends has to stay readable */
  .chip.allday {
    background: color-mix(in srgb, var(--c) 24%, transparent);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--c) 70%, var(--text));
    font-weight: 500;
  }
  .chip.allday:hover {
    background: color-mix(in srgb, var(--c) 38%, transparent);
  }
  .chip.active {
    background: var(--c);
    color: var(--ink);
  }
  .chip .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--c);
    /* light colors (yellow) keep an edge on a light ground */
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--c) 60%, var(--text));
    flex-shrink: 0;
  }
  .chip.active .dot {
    background: var(--ink);
  }
  .chip .t {
    color: var(--text-2);
    font-variant-numeric: tabular-nums;
    flex-shrink: 0;
  }
  .chip.active .t {
    color: inherit;
  }
  .lbl {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .more {
    font-size: 12px;
    color: var(--text-2);
    text-align: left;
    padding: 0 5px;
    font-weight: 500;
  }
  .more:hover {
    color: var(--text);
  }

  /* ----- week / day ----- */
  .timed {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  .col-head,
  .allday-row,
  .hours-inner {
    display: grid;
    grid-template-columns: 56px repeat(var(--cols), minmax(0, 1fr));
  }
  .col-head {
    border-bottom: 0.5px solid var(--separator);
  }
  .day-head {
    display: flex;
    align-items: baseline;
    justify-content: center;
    gap: 5px;
    padding: 6px 0;
    border-radius: 0;
  }
  .day-head:hover {
    background: var(--bg-hover);
  }
  .wd {
    font-size: 12px;
    color: var(--text-2);
  }
  .dn {
    font-size: 17px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .day-head.today .dn {
    color: var(--accent-fg);
    background: var(--accent);
    border-radius: 13px;
    min-width: 26px;
    padding: 0 6px;
  }
  .allday-row {
    border-bottom: 0.5px solid var(--separator-strong);
    max-height: 96px;
    overflow-y: auto;
  }
  .gutter.label {
    font-size: 11px;
    color: var(--text-2);
    text-align: right;
    padding: 4px 6px 4px 0;
    line-height: 1.15;
  }
  .allday-col {
    min-height: 26px;
    padding: 3px 2px;
    border-left: 0.5px solid var(--separator);
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .hours {
    flex: 1;
    overflow-y: auto;
    min-height: 0;
  }
  .hours:focus-visible {
    outline-offset: -2px;
  }
  .hours-inner {
    position: relative;
  }
  .hours-inner .gutter {
    position: relative;
  }
  .hour-label {
    position: absolute;
    right: 8px;
    transform: translateY(-50%);
    font-size: 11px;
    color: var(--text-2);
    font-variant-numeric: tabular-nums;
  }
  .day-col {
    position: relative;
    /* indent of overlapping events: wider in the day view */
    --indent: max(14px, 7%);
    border-left: 0.5px solid var(--separator);
    background-image: repeating-linear-gradient(
      to bottom,
      var(--separator) 0,
      var(--separator) 0.5px,
      transparent 0.5px,
      transparent 48px
    );
  }
  .day-col.today {
    background-color: color-mix(in srgb, var(--accent) 4%, transparent);
  }
  .block {
    position: absolute;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 1px;
    padding: 1px 5px;
    border-radius: 5px;
    overflow: hidden;
    text-align: left;
    background: color-mix(in srgb, var(--c) 22%, var(--bg));
    color: var(--text);
    /* the whole edge says the calendar, darkened so that light colors show too */
    border: 1px solid color-mix(in srgb, var(--c) 70%, var(--text));
    /* border in the background color: overlapping events stay distinct */
    box-shadow: 0 0 0 1px var(--bg);
    font-size: 12px;
    line-height: 14px;
  }
  .block:hover {
    background: color-mix(in srgb, var(--c) 28%, var(--bg));
  }
  .block.past {
    background: color-mix(in srgb, var(--c) 10%, var(--bg));
    color: var(--text-2);
    border-color: color-mix(in srgb, var(--c) 55%, var(--text-3));
  }
  .block.past:hover {
    background: color-mix(in srgb, var(--c) 20%, var(--bg));
  }
  .block.active {
    background: var(--c);
    color: var(--ink);
    border-color: color-mix(in srgb, var(--c) 70%, var(--text));
  }
  .block.narrow {
    padding: 1px 2px;
    font-size: 11px;
  }
  .block.narrow .b-title {
    overflow-wrap: break-word;
    hyphens: auto;
  }
  .block.short {
    flex-direction: row;
    align-items: center;
    gap: 5px;
    padding-top: 0;
    padding-bottom: 0;
  }
  .b-title {
    font-weight: 600;
    max-width: 100%;
    overflow: hidden;
    overflow-wrap: anywhere;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: var(--lines);
    line-clamp: var(--lines);
    flex-shrink: 0;
  }
  .b-title.one {
    display: block;
    white-space: nowrap;
    text-overflow: ellipsis;
    flex-shrink: 1;
    min-width: 0;
  }
  /* in short blocks the time gives room to the title */
  .block.short .b-time {
    flex-shrink: 1000;
    min-width: 0;
    text-overflow: clip;
  }
  .b-icon {
    display: inline-flex;
    vertical-align: -1px;
    margin-right: 3px;
  }
  .b-time {
    color: var(--text-2);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 100%;
    font-variant-numeric: tabular-nums;
    flex-shrink: 0;
  }
  .block.active .b-time {
    color: inherit;
  }
  /* over: the mark fades, the words stay readable */
  .chip.past:not(.active) {
    color: var(--text-2);
    font-weight: 400;
  }
  /* over: hollow, and still 3:1 against the ground (yellow on white too) */
  .chip.past:not(.active, .allday) .dot {
    background: transparent;
    box-shadow: inset 0 0 0 2px color-mix(in srgb, var(--c) 60%, var(--text));
  }
  .chip.allday.past:not(.active) {
    background: color-mix(in srgb, var(--c) 10%, transparent);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--c) 55%, var(--text-3));
  }
  .chip.allday.past:hover:not(.active) {
    background: color-mix(in srgb, var(--c) 22%, transparent);
  }
  .now {
    position: absolute;
    left: 0;
    right: 0;
    height: 2px;
    background: var(--accent);
    pointer-events: none;
    z-index: 2;
  }
  .now::before {
    content: "";
    position: absolute;
    left: -5px;
    top: -4px;
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: var(--accent);
  }
</style>
