import { locale, t } from "./i18n";

// Formatters created once: toLocale*String with options creates a new one on
// every call, that is for every row of the list on every render.
const fmtTime = new Intl.DateTimeFormat(locale, { hour: "2-digit", minute: "2-digit" });
// short forms: the list's date column stays narrow ("Wed", "14 Dec", "14 Dec 2025")
const fmtWeekday = new Intl.DateTimeFormat(locale, { weekday: "short" });
const fmtDayMonth = new Intl.DateTimeFormat(locale, { day: "numeric", month: "short" });
const fmtShort = new Intl.DateTimeFormat(locale, { day: "numeric", month: "short", year: "numeric" });
const fmtLong = new Intl.DateTimeFormat(locale, {
  weekday: "long",
  day: "numeric",
  month: "long",
  year: "numeric",
  hour: "2-digit",
  minute: "2-digit",
});

/** Today's midnight, recomputed only when the day changes. */
let today = { start: 0, until: 0 };
function todayStart(): number {
  const now = Date.now();
  if (now >= today.until) {
    const d = new Date(now);
    const start = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
    today = { start, until: new Date(d.getFullYear(), d.getMonth(), d.getDate() + 1).getTime() };
  }
  return today.start;
}

export function shortDate(ts: number | null): string {
  if (!ts) return "";
  const d = new Date(ts * 1000);
  const dayStart = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const days = Math.round((todayStart() - dayStart) / 86_400_000);
  if (days === 0) return fmtTime.format(d);
  if (days === 1) return t("Yesterday");
  if (days > 1 && days < 7) {
    const w = fmtWeekday.format(d).replace(/\.$/, "");
    return w[0].toUpperCase() + w.slice(1);
  }
  return d.getFullYear() === new Date().getFullYear() ? fmtDayMonth.format(d) : fmtShort.format(d);
}

export function longDate(ts: number | null): string {
  if (!ts) return "";
  return fmtLong.format(new Date(ts * 1000));
}

export function fileSize(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(0)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

const palette = ["#ff9f0a", "#ff375f", "#bf5af2", "#5e5ce6", "#0a84ff", "#30b0c7", "#34c759", "#a2845e"];

export function avatarColor(seed: string): string {
  let h = 0;
  for (const c of seed) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return palette[h % palette.length];
}

export function initials(name: string): string {
  const parts = name.replace(/[^\p{L}\p{N} ]/gu, " ").trim().split(/\s+/);
  return ((parts[0]?.[0] ?? "?") + (parts.length > 1 ? parts[parts.length - 1][0] : "")).toUpperCase();
}

/** Removes control and text-direction characters (RTLO) before showing a name. */
export function safeName(name: string): string {
  return name.replace(/[\u0000-\u001f\u007f-\u009f\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069\ufeff]/g, "");
}

/** Does the display name contain an email address different from the real one? */
export function misleadingName(name: string | null | undefined, address: string): string | null {
  const m = name?.match(/[\w.+-]+@[\w-]+(?:\.[\w-]+)+/);
  return m && m[0].toLowerCase() !== address.toLowerCase() ? m[0] : null;
}
