import { api, errorText, type AccountError, type CalendarInfo, type CalEvent, type EventDraft } from "./api.js";
import { app } from "./state.svelte.js";
import { locale, t } from "./i18n";

export type CalView = "day" | "week" | "month";

// ---------- dates in local time ----------

export const DAY_MS = 86_400_000;

export function startOfDay(d: Date) {
  return new Date(d.getFullYear(), d.getMonth(), d.getDate());
}
/** +n calendar days (correct across daylight saving changes too) */
export function addDays(d: Date, n: number) {
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() + n, d.getHours(), d.getMinutes());
}
/** Monday of the week */
export function startOfWeek(d: Date) {
  return addDays(startOfDay(d), -((d.getDay() + 6) % 7));
}
export function sameDay(a: Date, b: Date) {
  return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
}
const pad = (n: number) => String(n).padStart(2, "0");
export function ymd(d: Date) {
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}
export function hm(d: Date) {
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
}
export function parseYmd(s: string) {
  const [y, m, d] = s.split("-").map(Number);
  return new Date(y, (m || 1) - 1, d || 1);
}

/** First cell of the month grid (Monday) and 6 weeks. */
function monthGrid(d: Date) {
  const from = startOfWeek(new Date(d.getFullYear(), d.getMonth(), 1));
  return { from, to: addDays(from, 42) };
}

/** Colors for calendars that do not provide one (same scale as Apple Calendar). */
const PALETTE = ["#0a84ff", "#34c759", "#ff9500", "#af52de", "#ff2d55", "#5ac8fa", "#ffcc00", "#a2845e"];

export interface Editing {
  /** null = new event */
  event: CalEvent | null;
  calendar: string;
  draft: EventDraft;
}

function load<T>(key: string, fallback: T): T {
  try {
    const v = localStorage.getItem(key);
    return v ? (JSON.parse(v) as T) : fallback;
  } catch {
    return fallback;
  }
}

class CalendarState {
  calendars = $state.raw<CalendarInfo[]>([]);
  /** hidden calendars (URL → true), remembered */
  hidden = $state<Record<string, boolean>>(load("cal.hidden", {}));
  view = $state<CalView>(load<CalView>("cal.view", "week"));
  cursor = $state(startOfDay(new Date()));
  events = $state.raw<CalEvent[]>([]);
  loading = $state(false);
  errors = $state.raw<AccountError[]>([]);
  editing = $state<Editing | null>(null);
  /** event open in the details popover */
  selected = $state<{ ev: CalEvent; x: number; y: number } | null>(null);
  /** the popover asks how much of a repeating event to delete */
  choosing = $state(false);

  /** Opens the details of an event next to a point. */
  open(ev: CalEvent, x: number, y: number) {
    this.choosing = false;
    this.selected = { ev, x, y };
  }
  canEdit(ev: CalEvent) {
    return !(this.calendar(ev.calendar)?.readOnly ?? true);
  }

  /** events per month (key = month grid), to navigate without waiting */
  private cache = new Map<string, { at: number; events: CalEvent[] }>();
  private token = 0;
  /** the calendars have been asked for, and have arrived (there may be none) */
  listed = $state(false);

  visible = $derived(this.events.filter((e) => !this.hidden[e.calendar]));

  get range() {
    const c = this.cursor;
    if (this.view === "day") return { from: c, to: addDays(c, 1) };
    if (this.view === "week") {
      const from = startOfWeek(c);
      return { from, to: addDays(from, 7) };
    }
    return monthGrid(c);
  }

  get title() {
    const c = this.cursor;
    if (this.view === "month") return c.toLocaleDateString(locale, { month: "long", year: "numeric" });
    if (this.view === "day") return c.toLocaleDateString(locale, { weekday: "long", day: "numeric", month: "long", year: "numeric" });
    const { from } = this.range;
    const to = addDays(from, 6);
    const sameMonth = from.getMonth() === to.getMonth();
    const a = from.toLocaleDateString(locale, sameMonth ? { day: "numeric" } : { day: "numeric", month: "short" });
    return `${a} – ${to.toLocaleDateString(locale, { day: "numeric", month: "short", year: "numeric" })}`;
  }

  calendar(url: string) {
    return this.calendars.find((c) => c.url === url) ?? null;
  }
  /** Calendar color: only `#rrggbb` (it ends up in `style`, no other CSS). */
  colorOf(url: string) {
    const i = this.calendars.findIndex((c) => c.url === url);
    const c = this.calendars[i]?.color;
    return c && /^#[0-9a-f]{6}$/i.test(c) ? c : PALETTE[Math.max(0, i) % PALETTE.length];
  }
  get writable() {
    return this.calendars.filter((c) => !c.readOnly);
  }

  setView(v: CalView) {
    this.selected = null;
    this.view = v;
    localStorage.setItem("cal.view", JSON.stringify(v));
    this.load();
  }
  toggle(url: string) {
    this.hidden = { ...this.hidden, [url]: !this.hidden[url] };
    localStorage.setItem("cal.hidden", JSON.stringify(this.hidden));
  }
  go(step: number) {
    this.selected = null;
    const c = this.cursor;
    this.cursor =
      this.view === "month"
        ? new Date(c.getFullYear(), c.getMonth() + step, 1)
        : addDays(c, step * (this.view === "week" ? 7 : 1));
    this.load();
  }
  today() {
    this.selected = null;
    this.cursor = startOfDay(new Date());
    this.load();
  }
  goto(d: Date, view?: CalView) {
    this.cursor = startOfDay(d);
    if (view) this.setView(view);
    else this.load();
  }

  async listCalendars(force = false) {
    try {
      const r = await api.calendarList(force);
      this.calendars = r.calendars;
      this.errors = r.errors;
      this.listed = true;
    } catch (e) {
      app.notify(errorText(e), "error");
    }
  }

  /**
   * Events of the month containing the day shown. From the cache immediately,
   * from the server if missing or older than two minutes (or with `force`).
   */
  async load(force = false) {
    if (!this.listed || force) await this.listCalendars(force);
    const grid = monthGrid(this.cursor);
    // the week view can go past the month grid: widen it
    const from = new Date(Math.min(grid.from.getTime(), this.range.from.getTime()));
    const to = new Date(Math.max(grid.to.getTime(), this.range.to.getTime()));
    const key = `${from.getTime()}-${to.getTime()}`;
    const hit = this.cache.get(key);
    if (hit) this.events = hit.events;
    if (hit && !force && Date.now() - hit.at < 120_000) return;
    const token = ++this.token;
    this.loading = true;
    try {
      const r = await api.calendarEvents(from.getTime(), to.getTime());
      this.cache.set(key, { at: Date.now(), events: r.events });
      if (token !== this.token) return;
      this.events = r.events;
      if (r.errors.length) this.errors = [...this.errors.filter((e) => !r.errors.some((x) => x.account === e.account)), ...r.errors];
    } catch (e) {
      if (token === this.token) app.notify(errorText(e), "error");
    } finally {
      if (token === this.token) this.loading = false;
    }
  }

  /** After a change: the cache is no longer valid. */
  private async reload() {
    this.cache.clear();
    await this.load(true);
  }

  // ---------- editing ----------

  /** New event: from the given day/time, or from the next full hour. */
  newEvent(at?: Date, allDay = false) {
    const cal = this.defaultCalendar();
    if (!cal) return app.notify(t("No editable calendar: check the accounts in the settings"), "error");
    let start = at ? new Date(at) : new Date();
    if (!at) {
      start = new Date(this.cursor.getFullYear(), this.cursor.getMonth(), this.cursor.getDate(), new Date().getHours() + 1);
    }
    const end = new Date(start.getTime() + 3_600_000);
    this.selected = null;
    this.editing = {
      event: null,
      calendar: cal.url,
      draft: {
        title: "",
        location: "",
        notes: "",
        allDay,
        start: allDay ? ymd(start) : `${ymd(start)}T${hm(start)}`,
        end: allDay ? ymd(start) : `${ymd(end)}T${hm(end)}`,
        repeat: "",
      },
    };
  }

  private defaultCalendar() {
    const last = localStorage.getItem("cal.default");
    const visible = this.writable.filter((c) => !this.hidden[c.url]);
    return this.writable.find((c) => c.url === last) ?? visible[0] ?? this.writable[0] ?? null;
  }

  edit(ev: CalEvent) {
    const s = new Date(ev.start);
    const e = new Date(ev.end);
    // all-day events: in the form the end is the last day included
    const lastDay = ev.allDay ? addDays(startOfDay(e), -1) : e;
    this.selected = null;
    this.editing = {
      event: ev,
      calendar: ev.calendar,
      draft: {
        title: ev.title === t("(untitled)") ? "" : ev.title,
        location: ev.location ?? "",
        notes: ev.notes ?? "",
        allDay: ev.allDay,
        start: ev.allDay ? ymd(s) : `${ymd(s)}T${hm(s)}`,
        end: ev.allDay ? ymd(lastDay < s ? s : lastDay) : `${ymd(e)}T${hm(e)}`,
        repeat: null,
      },
    };
  }

  async save(ed: Editing) {
    const cal = this.calendar(ed.calendar);
    if (!cal) throw new Error(t("Calendar not found"));
    if (ed.event) {
      const ev = ed.event;
      await api.calendarUpdate(ev.account, ev.href, ev.etag, ev.recurring ? ev.occurrence : null, ed.draft);
    } else {
      await api.calendarCreate(cal.account, cal.url, ed.draft);
      localStorage.setItem("cal.default", cal.url);
    }
    this.editing = null;
    app.notify(ed.event ? t("Event updated") : t("Event created"));
    await this.reload();
  }

  /** Asks first: from here there is no way back. */
  async askRemove(ev: CalEvent, onlyThis = false) {
    const ok = await app.ask({
      title: !ev.recurring ? t("Delete this event?") : onlyThis ? t("Delete only this event of the series?") : t("Delete the whole series?"),
      text: `${ev.title}\n${eventDay(ev)}, ${timeRange(ev)}`,
      ok: t("Delete"),
      danger: true,
    });
    if (ok) await this.remove(ev, onlyThis);
  }

  /** `onlyThis`: for a series deletes only this occurrence. */
  async remove(ev: CalEvent, onlyThis: boolean) {
    this.selected = null;
    this.editing = null;
    // removed from the view immediately; if the server refuses, reload
    this.events = this.events.filter((e) => (onlyThis ? e.id !== ev.id : e.href !== ev.href));
    try {
      await api.calendarDelete(ev.account, ev.href, ev.etag, ev.recurring && onlyThis ? ev.occurrence : null);
      app.notify(ev.recurring && !onlyThis ? t("Series deleted") : t("Event deleted"));
    } catch (e) {
      app.notify(errorText(e), "error");
    }
    await this.reload();
  }
}

export const cal = new CalendarState();

/** "in 25 min", "in progress · until 11:30", "tomorrow"; nothing for the distant past. */
export function relativeTime(ev: CalEvent, now: number): { text: string; live: boolean } | null {
  const mins = (ms: number) => Math.round(ms / 60_000);
  const span = (m: number) => (m < 60 ? t("{0} min", m) : m < 24 * 60 ? t("{0} h", (Math.round(m / 6) / 10).toLocaleString(locale)) : "");
  if (now >= ev.start && now < ev.end) {
    if (ev.allDay) return { text: t("today"), live: true };
    const left = mins(ev.end - now);
    return { text: left < 60 ? t("in progress · ends in {0} min", left) : t("in progress · until {0}", hm(new Date(ev.end))), live: true };
  }
  if (now >= ev.end) return now - ev.end < DAY_MS ? { text: t("ended"), live: false } : null;
  const days = Math.round((startOfDay(new Date(ev.start)).getTime() - startOfDay(new Date(now)).getTime()) / DAY_MS);
  const m = mins(ev.start - now);
  if (!ev.allDay && m < 12 * 60) return { text: m < 1 ? t("about to start") : t("in {0}", span(m)), live: m <= 15 };
  if (days === 0) return { text: t("today"), live: false };
  if (days === 1) return { text: t("tomorrow"), live: false };
  if (days < 14) return { text: t("in {0} days", days), live: false };
  return null;
}

/** "Tuesday, 22 December 2026"; capital first letter in every language */
export function eventDay(ev: CalEvent) {
  const day = new Date(ev.start).toLocaleDateString(locale, { weekday: "long", day: "numeric", month: "long", year: "numeric" });
  return day.charAt(0).toLocaleUpperCase(locale) + day.slice(1);
}

/** "10:00 – 11:30", "All day", "24 – 26 Dec". */
export function timeRange(ev: CalEvent) {
  const s = new Date(ev.start);
  const e = new Date(ev.end);
  if (ev.allDay) {
    const last = addDays(startOfDay(e), -1);
    if (sameDay(s, last) || last < s) return t("All day");
    const f: Intl.DateTimeFormatOptions = { day: "numeric", month: "short" };
    return `${s.toLocaleDateString(locale, f)} – ${last.toLocaleDateString(locale, f)}`;
  }
  if (sameDay(s, e)) return `${hm(s)} – ${hm(e)}`;
  const f: Intl.DateTimeFormatOptions = { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" };
  return `${s.toLocaleString(locale, f)} – ${e.toLocaleString(locale, f)}`;
}
