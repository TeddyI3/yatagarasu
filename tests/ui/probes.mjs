// What the tests ask a page (these functions run inside it: nothing from outside) and a screenshot.
import { inflateSync } from "node:zlib";
import { contrast, parseColor } from "../../src/lib/mailstyle.ts";

/**
 * Every visible text, in the emails' frames too, with its contrast against what is behind it and
 * the least it needs (WCAG 2.2, 1.4.3: 4.5, or 3 if large). Disabled controls are exempt. On a
 * gradient the worst of its colors counts. `mail`: it is in an email's frame.
 */
export const texts = () => {
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 1;
  const g = canvas.getContext("2d", { willReadFrequently: true });
  const known = new Map();
  const rgba = (color) => {
    if (!known.has(color)) {
      g.clearRect(0, 0, 1, 1);
      g.fillStyle = "#000";
      g.fillStyle = color;
      g.fillRect(0, 0, 1, 1);
      const [r, gr, b, a] = g.getImageData(0, 0, 1, 1).data;
      known.set(color, [r, gr, b, a / 255]);
    }
    return known.get(color);
  };
  const over = (top, under) => [0, 1, 2].map((i) => top[i] * top[3] + under[i] * (1 - top[3])).concat(1);
  const channel = (v) => ((v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
  const luminance = (c) => 0.2126 * channel(c[0]) + 0.7152 * channel(c[1]) + 0.0722 * channel(c[2]);
  const contrast = (a, b) => {
    const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
    return (hi + 0.05) / (lo + 0.05);
  };
  const styleOf = (el) => el.ownerDocument.defaultView.getComputedStyle(el);
  const parentOf = (el) => el.parentElement ?? el.ownerDocument.defaultView.frameElement;
  const stops = (style) => (/gradient\(/.test(style.backgroundImage) ? style.backgroundImage.match(/(?:rgba?|oklch|oklab|color|lab|lch)\([^()]*\)/g) ?? [] : []);
  /** the colors that can be behind the content of `el` */
  const ground = (el) => {
    const layers = [];
    for (let e = el; e; e = parentOf(e)) {
      const style = styleOf(e);
      const opacity = Number(style.opacity);
      const colors = (stops(style).length ? stops(style) : [style.backgroundColor]).map(rgba).map((c) => [c[0], c[1], c[2], c[3] * opacity]);
      if (colors.some((c) => c[3] > 0)) layers.push(colors);
      if (colors.every((c) => c[3] >= 0.999)) break;
    }
    return layers.reverse().reduce((under, colors) => under.flatMap((u) => colors.map((c) => over(c, u))), [[255, 255, 255, 1]]);
  };
  const rows = [];
  const look = (doc, dx, dy) => {
    const walker = doc.createTreeWalker(doc.body, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      const el = node.parentElement;
      if (!node.data.trim() || /^(STYLE|SCRIPT|OPTION|TITLE)$/.test(el.tagName)) continue;
      if (!el.checkVisibility({ opacityProperty: true, visibilityProperty: true })) continue;
      if (el.closest(":disabled, [aria-disabled=true], [inert]")) continue;
      const range = doc.createRange();
      range.selectNodeContents(node);
      const r = range.getBoundingClientRect();
      const x = r.x + r.width / 2, y = r.y + r.height / 2;
      if (r.width < 2 || r.height < 2) continue;
      const top = document.elementFromPoint(x + dx, y + dy);
      if (!top) continue;
      // under a dialog, or scrolled out of its box
      const outer = doc === document ? el : doc.defaultView.frameElement;
      if (!(top === outer || top.contains(outer) || outer.contains(top))) continue;
      const style = styleOf(el);
      const clipped = style.webkitTextFillColor === "rgba(0, 0, 0, 0)";
      const inks = clipped ? stops(style).map(rgba) : [rgba(style.color)];
      let opacity = 1;
      for (let e = el; e; e = parentOf(e)) opacity *= Number(styleOf(e).opacity);
      const behind = ground(clipped ? parentOf(el) : el);
      const ratio = Math.min(...behind.flatMap((b) => inks.map((i) => contrast(over([i[0], i[1], i[2], i[3] * opacity], b), b))));
      const px = parseFloat(style.fontSize);
      const large = px >= 24 || (px >= 18.66 && Number(style.fontWeight) >= 700);
      rows.push({ text: node.data.trim().slice(0, 40), ratio: Math.round(ratio * 100) / 100, needs: large ? 3 : 4.5, mail: doc !== document, color: style.color, on: behind[0].slice(0, 3).map(Math.round).join(","), at: `${el.tagName.toLowerCase()}.${el.classList[0] ?? ""}` });
    }
  };
  look(document, 0, 0);
  // the hints inside empty fields
  for (const el of document.querySelectorAll("input, textarea")) {
    const r = el.getBoundingClientRect();
    if (!el.placeholder || el.value || el.disabled || !el.checkVisibility() || document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2) !== el) continue;
    const color = getComputedStyle(el, "::placeholder").color;
    const behind = ground(el);
    const ratio = Math.min(...behind.map((b) => contrast(over(rgba(color), b), b)));
    rows.push({ text: el.placeholder.slice(0, 40), ratio: Math.round(ratio * 100) / 100, needs: 4.5, mail: false, color, on: behind[0].slice(0, 3).map(Math.round).join(","), at: "placeholder" });
  }
  for (const frame of document.querySelectorAll("iframe")) {
    const r = frame.getBoundingClientRect();
    if (frame.contentDocument?.body) look(frame.contentDocument, r.x, r.y);
  }
  return rows;
};

/** Controls a screen reader would announce without a name. */
export const nameless = () => {
  const text = (ids) => (ids ?? "").split(/\s+/).map((id) => document.getElementById(id)?.textContent ?? "").join(" ").trim();
  const nameOf = (el) =>
    el.getAttribute("aria-label") || text(el.getAttribute("aria-labelledby")) || [...(el.labels ?? [])].map((l) => l.textContent).join(" ").trim() ||
    (/^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName) ? "" : el.textContent.trim()) || el.title;
  return [...document.querySelectorAll("button, a[href], input, select, textarea, iframe, [role=button], [role=option], [role=dialog], [role=alertdialog], [role=listbox], [role=menu], [tabindex='0']")]
    .filter((el) => el.checkVisibility({ visibilityProperty: true }) && el.type !== "hidden" && !el.closest("[aria-hidden=true]") && !nameOf(el))
    .map((el) => el.outerHTML.slice(0, 140));
};

/**
 * Controls hard to hit (WCAG 2.2, 2.5.8): under 24×24 px and with another one so near that a circle
 * of 24 px around its centre would touch it. Not here: links in a text; the events of the week, whose
 * height is their duration; those of the month, small so that a day shows four (the day itself, one
 * click away, has them large); and what is behind a dialog.
 */
export const tooSmall = () => {
  const front = [...document.querySelectorAll("[aria-modal=true], .ctx, .popover")].at(-1) ?? document;
  const all = [...front.querySelectorAll("button, a[href], input, select, textarea, summary, [role=button]")]
    .filter((e) => e.checkVisibility({ visibilityProperty: true }) && !e.disabled && !e.matches(".block, .cell .chip, .cell .more") && !e.closest(".plain, .rich"))
    // the label of a field is part of it
    .map((e) => [e, (e.closest("label") ?? e).getBoundingClientRect()])
    .filter(([, r]) => r.width && r.height && r.bottom > 0 && r.top < innerHeight);
  const centre = (r) => [r.x + r.width / 2, r.y + r.height / 2];
  const small = (r) => r.width < 24 || r.height < 24;
  const near = ([x, y], r) => Math.hypot(Math.max(r.left - x, 0, x - r.right), Math.max(r.top - y, 0, y - r.bottom)) < 12;
  return all
    .filter(([e, r]) => small(r) && all.some(([o, q]) => o !== e && !o.contains(e) && !e.contains(o) && (near(centre(r), q) || (small(q) && Math.hypot(centre(r)[0] - centre(q)[0], centre(r)[1] - centre(q)[1]) < 24))))
    .map(([e, r]) => `${(e.getAttribute("aria-label") || e.innerText || e.placeholder || e.type || "").trim().split("\n")[0].slice(0, 40)} (${e.tagName.toLowerCase()}.${e.className}): ${Math.round(r.width)}×${Math.round(r.height)}`);
};

/** Texts of the app under 11 px (keys, hours and initials are 11, the rest is at least 12). */
export const tiny = () => {
  const found = [];
  const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (walk.nextNode()) {
    const { data, parentElement: e } = walk.currentNode;
    if (!data.trim() || /^(STYLE|SCRIPT|NOSCRIPT)$/.test(e.tagName) || !e.checkVisibility({ visibilityProperty: true })) continue;
    if (parseFloat(getComputedStyle(e).fontSize) < 11) found.push(`${getComputedStyle(e).fontSize}: ${data.trim().slice(0, 40)}`);
  }
  return found;
};

/** The boxes and radio buttons in view, and where they are: for `faint`. */
export const toggles = () =>
  [...document.querySelectorAll("input[type=checkbox], input[type=radio]")]
    .map((e) => [e, e.getBoundingClientRect()])
    .filter(([e, r]) => !e.disabled && document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2) === e)
    .map(([e, { x, y, width, height }]) => ({ name: `${e.getAttribute("aria-label") || e.closest("label")?.innerText.trim().split("\n")[0]} (${e.type}, ${e.checked ? "on" : "off"})`, x, y, width, height }));

/** The fields in view that have an edge of their own, and where they are: for `edgeless`. The composer's rows are lines with a label. */
export const fields = () => {
  const front = [...document.querySelectorAll("[role=dialog], [role=alertdialog]")].at(-1) ?? document;
  return [...front.querySelectorAll(".field, .sfield, select.provider, .panel .composer")]
    .map((e) => [e, e.getBoundingClientRect()])
    // whole in view, not half scrolled away, and without the focus, which draws its own edge
    .filter(([e, r]) => !e.disabled && !e.contains(document.activeElement) && [r.y + 3, r.y + r.height - 3].every((y) => e.contains(document.elementFromPoint(r.x + r.width / 2, y))))
    .map(([e, { x, y, width, height }]) => ({ name: e.getAttribute("aria-label") || e.closest("label")?.innerText.trim().split("\n")[0] || e.className, x, y, width, height }));
};

/** What sticks out of the window with no way to scroll to it: the page itself, dialogs and menus, controls. */
export const outside = () => {
  const found = [];
  const out = (r) => r.left < -1 || r.top < -1 || r.right > innerWidth + 1 || r.bottom > innerHeight + 1;
  const say = (e, r) => found.push(`${e.tagName.toLowerCase()} “${(e.getAttribute("aria-label") || e.innerText || "").trim().slice(0, 30)}” ${[r.left, r.top, r.right, r.bottom].map(Math.round)}`);
  const scrolls = (e) => {
    const { overflowX, overflowY } = getComputedStyle(e);
    return (/auto|scroll/.test(overflowY) && e.scrollHeight > e.clientHeight) || (/auto|scroll/.test(overflowX) && e.scrollWidth > e.clientWidth);
  };
  const root = document.documentElement;
  if (root.scrollWidth > innerWidth) found.push(`the page is ${root.scrollWidth - innerWidth} px too wide`);
  const dialogs = [...document.querySelectorAll("[role=dialog], [role=alertdialog]")];
  for (const e of [...dialogs, ...document.querySelectorAll("[role=menu], [role=status]")]) {
    const r = e.getBoundingClientRect();
    if (e.checkVisibility() && r.width && out(r)) say(e, r);
  }
  // behind a dialog nothing can be reached anyway
  for (const e of (dialogs.at(-1) ?? document).querySelectorAll("button, input, select, textarea, a[href], [role=menuitem]")) {
    const r = e.getBoundingClientRect();
    if (!e.checkVisibility({ visibilityProperty: true, opacityProperty: true }) || !r.width || !r.height || !out(r)) continue;
    let p = e.parentElement;
    while (p && !scrolls(p)) p = p.parentElement;
    if (!p) say(e, r);
  }
  return found;
};

/** Buttons whose label does not fit, and anything that makes the window scroll sideways. */
export const cut = () => {
  const out = [...document.querySelectorAll("button, .btn, [role=tab], h1, h2")].filter((e) => e.checkVisibility() && e.scrollWidth > e.clientWidth + 1 && getComputedStyle(e).textOverflow !== "ellipsis").map((e) => `${e.innerText.trim().slice(0, 40)} (${e.className}): ${e.scrollWidth} in ${e.clientWidth}`);
  const past = document.documentElement.scrollWidth - innerWidth;
  return past > 0 ? [...out, `the window scrolls sideways by ${past}`] : out;
};

/** An 8-bit PNG: { width, height, at(x, y) → [r, g, b] }. */
export function decode(png) {
  let width = 0, height = 0, n = 0;
  const data = [];
  for (let at = 8; at < png.length; ) {
    const length = png.readUInt32BE(at);
    const type = png.toString("latin1", at + 4, at + 8);
    const body = png.subarray(at + 8, at + 8 + length);
    if (type === "IHDR") {
      [width, height, n] = [body.readUInt32BE(0), body.readUInt32BE(4), { 2: 3, 6: 4 }[body[9]]];
      if (body[8] !== 8 || !n || body[12]) throw new Error("a PNG of a kind not expected");
    } else if (type === "IDAT") data.push(body);
    at += length + 12;
  }
  const raw = inflateSync(Buffer.concat(data));
  const line = width * n;
  const px = Buffer.alloc(line * height);
  for (let y = 0; y < height; y++) {
    const filter = raw[y * (line + 1)];
    const from = y * (line + 1) + 1, to = y * line;
    for (let i = 0; i < line; i++) {
      const left = i >= n ? px[to + i - n] : 0;
      const up = y ? px[to - line + i] : 0;
      let add = 0;
      if (filter === 1) add = left;
      else if (filter === 2) add = up;
      else if (filter === 3) add = (left + up) >> 1;
      else if (filter === 4) {
        const corner = i >= n && y ? px[to - line + i - n] : 0;
        const p = left + up - corner;
        const a = Math.abs(p - left), b = Math.abs(p - up), c = Math.abs(p - corner);
        add = a <= b && a <= c ? left : b <= c ? up : corner;
      }
      px[to + i] = raw[from + i] + add;
    }
  }
  return { width, height, at: (x, y) => [px[y * line + x * n], px[y * line + x * n + 1], px[y * line + x * n + 2]] };
}

/**
 * Light areas of a screenshot inside `box` (12×12 squares with no dark pixel): text never makes
 * one, a white background does. Returns where the first few are.
 */
export function lightAreas(image, { x, y, width, height }, limit = 150) {
  const found = [];
  const S = 12;
  for (let top = Math.ceil(y); top + S <= y + height; top += S) {
    for (let left = Math.ceil(x); left + S <= x + width; left += S) {
      let light = true;
      for (let j = 0; j < S && light; j += 3) for (let i = 0; i < S && light; i += 3) light = image.at(left + i, top + j).reduce((s, v) => s + v) / 3 > limit;
      if (light) found.push(`${left},${top} rgb(${image.at(left + 6, top + 6)})`);
    }
  }
  return found;
}

/** Of the `toggles`, those hardly told from what is around them: under 3:1 all along a line across (WCAG 2.2, 1.4.11). */
export function faint(image, boxes) {
  const color = (x, y) => parseColor(`rgb(${image.at(x, y).join(", ")})`);
  return boxes.flatMap(({ name, x, y, width, height }) => {
    const left = Math.round(x), line = Math.round(y + height / 2);
    const ground = color(left - 5, line);
    const best = Math.max(...Array.from({ length: Math.round(width) + 4 }, (_, i) => contrast(color(left - 2 + i, line), ground)));
    return best < 3 ? [`${name}: ${best.toFixed(2)}`] : [];
  });
}

/** Of the `fields`, those whose left edge is under 3:1 against what is outside, or against the field itself (WCAG 2.2, 1.4.11). */
export function edgeless(image, boxes) {
  const color = (x, y) => parseColor(`rgb(${image.at(x, y).join(", ")})`);
  return boxes.flatMap(({ name, x, y, height }) => {
    const left = Math.round(x), line = Math.round(y + height / 2);
    const best = Math.max(...[-1, 0, 1].map((i) => Math.min(contrast(color(left + i, line), color(left - 4, line)), contrast(color(left + i, line), color(left + 4, line)))));
    return best < 3 ? [`${name}: ${best.toFixed(2)}`] : [];
  });
}
