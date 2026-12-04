// Event text (notes, location) as segments: plain text and links.
// Google Calendar descriptions contain HTML (<a>, <br>, <b>…): it is reduced
// to text + links, without ever inserting markup into the page.

import type { CalEvent } from "./api.js";

export interface Seg {
  text: string;
  /** http(s) or mailto */
  href?: string;
}

// explicit URLs, "www.…" and email addresses
const LINK_RE = /(https?:\/\/[^\s<>"]+|\bwww\.[a-z0-9-]+(?:\.[a-z0-9-]+)+[^\s<>"]*|\b[\w.+-]+@[a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,})/gi;

/** Removes trailing punctuation that is usually not part of the link. */
function trimTail(url: string): string {
  let u = url;
  for (;;) {
    const last = u.at(-1);
    if (!last) return u;
    if (".,;:!?'\"»".includes(last)) u = u.slice(0, -1);
    else if (last === ")" && (u.match(/\(/g)?.length ?? 0) < (u.match(/\)/g)?.length ?? 0)) u = u.slice(0, -1);
    else if (last === "]" && !u.includes("[")) u = u.slice(0, -1);
    else return u;
  }
}

/** Safe schemes only: everything else becomes text. */
export function safeHref(raw: string): string | undefined {
  const s = raw.trim();
  if (/^[\w.+-]+@[a-z0-9-]+(\.[a-z0-9-]+)*\.[a-z]{2,}$/i.test(s)) return `mailto:${s}`;
  try {
    const u = new URL(/^www\./i.test(s) ? `https://${s}` : s);
    return u.protocol === "https:" || u.protocol === "http:" || u.protocol === "mailto:" ? u.href : undefined;
  } catch {
    return undefined;
  }
}

export function linkify(text: string): Seg[] {
  const out: Seg[] = [];
  let last = 0;
  for (const m of text.matchAll(LINK_RE)) {
    const raw = trimTail(m[0]);
    const href = safeHref(raw);
    if (!href) continue;
    if (m.index > last) out.push({ text: text.slice(last, m.index) });
    out.push({ text: raw, href });
    last = m.index + raw.length;
  }
  if (last < text.length) out.push({ text: text.slice(last) });
  return merge(out);
}

const HTML_RE = /<\/?(a|br|p|div|span|b|i|u|strong|em|ul|ol|li|html|body|font|table|tr|td|h[1-6])\b[^>]*>|&(nbsp|amp|lt|gt|quot|#\d+);/i;
const BLOCK = new Set(["P", "DIV", "LI", "TR", "UL", "OL", "TABLE", "H1", "H2", "H3", "H4", "H5", "H6"]);

/**
 * Event notes: if they look like HTML (Google Calendar) they are read with
 * DOMParser, which runs no scripts and loads no resources; only the text and
 * the safe hrefs of links are kept.
 */
export function richText(raw: string | null | undefined): Seg[] {
  if (!raw) return [];
  if (!HTML_RE.test(raw)) return linkify(raw.trim());
  const doc = new DOMParser().parseFromString(raw, "text/html");
  const out: Seg[] = [];
  const nl = () => out.push({ text: "\n" });
  // start of a block: a line break only if not already at one
  const block = () => {
    const last = out.at(-1);
    if (last && !last.text.endsWith("\n")) nl();
  };
  const walk = (n: Node) => {
    if (n.nodeType === Node.TEXT_NODE) {
      out.push(...linkify((n.textContent ?? "").replace(/\s+/g, " ")));
      return;
    }
    if (!(n instanceof Element)) return;
    const tag = n.tagName;
    if (tag === "SCRIPT" || tag === "STYLE") return;
    if (tag === "BR") return nl();
    if (tag === "A") {
      const text = (n.textContent ?? "").replace(/\s+/g, " ").trim();
      const href = safeHref(n.getAttribute("href") ?? "");
      if (href) out.push({ text: text || href.replace(/^mailto:/, ""), href });
      else if (text) out.push(...linkify(text));
      return;
    }
    if (BLOCK.has(tag)) block();
    if (tag === "LI") out.push({ text: "• " });
    n.childNodes.forEach(walk);
    if (BLOCK.has(tag)) block();
  };
  doc.body.childNodes.forEach(walk);
  return tidy(merge(out));
}

/** Merges adjacent texts; at most one empty line at a time, no spaces at the edges. */
function merge(segs: Seg[]): Seg[] {
  const out: Seg[] = [];
  for (const s of segs) {
    const prev = out.at(-1);
    if (prev && !prev.href && !s.href) prev.text += s.text;
    else if (s.text) out.push({ ...s });
  }
  return out;
}
function tidy(segs: Seg[]): Seg[] {
  for (const s of segs) if (!s.href) s.text = s.text.replace(/[ \t]*\n[ \t]*/g, "\n").replace(/\n{3,}/g, "\n\n");
  if (segs[0] && !segs[0].href) segs[0].text = segs[0].text.trimStart();
  const last = segs.at(-1);
  if (last && !last.href) last.text = last.text.trimEnd();
  return segs.filter((s) => s.text);
}

/** Visible link texts (href → labels), for the "the text shows another site" warning. */
export function labelsOf(segs: Seg[]): Map<string, string[]> {
  const m = new Map<string, string[]>();
  for (const s of segs) if (s.href && s.text !== s.href) m.set(s.href, [...(m.get(s.href) ?? []), s.text]);
  return m;
}

// ---------- video calls ----------

const MEETING_HOSTS = /(^|\.)(meet\.google\.com|zoom\.us|zoom\.com|teams\.microsoft\.com|teams\.live\.com|webex\.com|whereby\.com|meet\.jit\.si|gotomeeting\.com|gotomeet\.me|facetime\.apple\.com|chime\.aws|skype\.com|meet\.lync\.com)$/i;

export function isMeeting(href: string): boolean {
  try {
    const u = new URL(href);
    return (u.protocol === "https:" || u.protocol === "http:") && MEETING_HOSTS.test(u.hostname);
  } catch {
    return false;
  }
}

/** Link to join: the server's, or the first video call link in location, URL or notes. */
export function meetingLink(ev: CalEvent): string | null {
  if (ev.conference) return safeHref(ev.conference) ?? null;
  const candidates = [
    ...linkify(ev.location ?? "").map((s) => s.href),
    ev.url,
    ...richText(ev.notes).map((s) => s.href),
  ];
  return candidates.find((h): h is string => !!h && isMeeting(h)) ?? null;
}

export function hostOf(href: string): string {
  try {
    return new URL(href).hostname.replace(/^www\./, "");
  } catch {
    return href;
  }
}

/** Map search for the location (text address, without a link). */
export function mapsUrl(place: string): string {
  return `https://www.google.com/maps/search/?api=1&query=${encodeURIComponent(place.trim())}`;
}

// calendar blocks ask for the link on every redraw: computed once per event
const meetingCache = new WeakMap<CalEvent, string | null>();
export function meetingOf(ev: CalEvent): string | null {
  let v = meetingCache.get(ev);
  if (v === undefined) meetingCache.set(ev, (v = meetingLink(ev)));
  return v;
}
