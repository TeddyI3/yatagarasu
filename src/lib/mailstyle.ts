// HTML email in the app's theme.
//
// In the dark theme a mail's own colours are rewritten one by one, by role:
// the page's white or light-grey ground becomes the card it sits on, other
// backgrounds darken keeping their hue, text lightens until it reads at 7.5:1
// on the card and at least 4.5:1 on any of those backgrounds, borders follow.
// Images are left alone. In the light theme mail shows as its sender designed
// it. The approach follows Dark Reader's (MIT) role curves as Hyperbox uses
// them, worked in OKLCH; the code is our own.
// Pure functions, no DOM: tests/mailstyle.test.ts runs under plain Node.

type RGB = [number, number, number];

/** CSS named colours ("grey" spellings are read as "gray"). */
const NAMES =
  "aliceblue f0f8ff antiquewhite faebd7 aqua 00ffff aquamarine 7fffd4 azure f0ffff beige f5f5dc bisque ffe4c4 black 000000 " +
  "blanchedalmond ffebcd blue 0000ff blueviolet 8a2be2 brown a52a2a burlywood deb887 cadetblue 5f9ea0 chartreuse 7fff00 " +
  "chocolate d2691e coral ff7f50 cornflowerblue 6495ed cornsilk fff8dc crimson dc143c cyan 00ffff darkblue 00008b darkcyan 008b8b " +
  "darkgoldenrod b8860b darkgray a9a9a9 darkgreen 006400 darkkhaki bdb76b darkmagenta 8b008b darkolivegreen 556b2f darkorange ff8c00 " +
  "darkorchid 9932cc darkred 8b0000 darksalmon e9967a darkseagreen 8fbc8f darkslateblue 483d8b darkslategray 2f4f4f darkturquoise 00ced1 " +
  "darkviolet 9400d3 deeppink ff1493 deepskyblue 00bfff dimgray 696969 dodgerblue 1e90ff firebrick b22222 floralwhite fffaf0 " +
  "forestgreen 228b22 fuchsia ff00ff gainsboro dcdcdc ghostwhite f8f8ff gold ffd700 goldenrod daa520 gray 808080 green 008000 " +
  "greenyellow adff2f honeydew f0fff0 hotpink ff69b4 indianred cd5c5c indigo 4b0082 ivory fffff0 khaki f0e68c lavender e6e6fa " +
  "lavenderblush fff0f5 lawngreen 7cfc00 lemonchiffon fffacd lightblue add8e6 lightcoral f08080 lightcyan e0ffff lightgoldenrodyellow fafad2 " +
  "lightgray d3d3d3 lightgreen 90ee90 lightpink ffb6c1 lightsalmon ffa07a lightseagreen 20b2aa lightskyblue 87cefa lightslategray 778899 " +
  "lightsteelblue b0c4de lightyellow ffffe0 lime 00ff00 limegreen 32cd32 linen faf0e6 magenta ff00ff maroon 800000 mediumaquamarine 66cdaa " +
  "mediumblue 0000cd mediumorchid ba55d3 mediumpurple 9370db mediumseagreen 3cb371 mediumslateblue 7b68ee mediumspringgreen 00fa9a " +
  "mediumturquoise 48d1cc mediumvioletred c71585 midnightblue 191970 mintcream f5fffa mistyrose ffe4e1 moccasin ffe4b5 navajowhite ffdead " +
  "navy 000080 oldlace fdf5e6 olive 808000 olivedrab 6b8e23 orange ffa500 orangered ff4500 orchid da70d6 palegoldenrod eee8aa " +
  "palegreen 98fb98 paleturquoise afeeee palevioletred db7093 papayawhip ffefd5 peachpuff ffdab9 peru cd853f pink ffc0cb plum dda0dd " +
  "powderblue b0e0e6 purple 800080 rebeccapurple 663399 red ff0000 rosybrown bc8f8f royalblue 4169e1 saddlebrown 8b4513 salmon fa8072 " +
  "sandybrown f4a460 seagreen 2e8b57 seashell fff5ee sienna a0522d silver c0c0c0 skyblue 87ceeb slateblue 6a5acd slategray 708090 " +
  "snow fffafa springgreen 00ff7f steelblue 4682b4 tan d2b48c teal 008080 thistle d8bfd8 tomato ff6347 turquoise 40e0d0 violet ee82ee " +
  "wheat f5deb3 white ffffff whitesmoke f5f5f5 yellow ffff00 yellowgreen 9acd32";
export const NAMED: ReadonlyMap<string, string> = new Map((NAMES.match(/\S+ \S+/g) ?? []).map((pair) => pair.split(" ") as [string, string]));

const fromHex = (h: string): RGB => [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16)) as RGB;

/** A CSS colour token in sRGB (0…255) with its alpha; null for what it cannot read (var(), system colours, …). */
function readColor(token: string): { rgb: RGB; a: number } | null {
  const v = token.trim().toLowerCase();
  if (v === "transparent") return { rgb: [0, 0, 0], a: 0 };
  const hex = v.match(/^#?([0-9a-f]{3}|[0-9a-f]{4}|[0-9a-f]{6}|[0-9a-f]{8})$/);
  if (hex && (v.startsWith("#") || hex[1].length === 6)) {
    const h = hex[1].length <= 4 ? [...hex[1]].map((x) => x + x).join("") : hex[1];
    return { rgb: fromHex(h), a: h.length === 8 ? parseInt(h.slice(6, 8), 16) / 255 : 1 };
  }
  const name = NAMED.get(v.replace("grey", "gray"));
  if (name) return { rgb: fromHex(name), a: 1 };
  const fn = v.match(/^(rgb|hsl)a?\(\s*([\d.+-]+)(%|deg)?[\s,]+([\d.]+)(%?)[\s,]+([\d.]+)(%?)(?:\s*[,/]\s*([\d.]+)(%?))?\s*\)$/);
  if (!fn) return null;
  const a = fn[8] === undefined ? 1 : Math.min(1, fn[9] ? Number(fn[8]) / 100 : Number(fn[8]));
  const [x, y, z] = [fn[2], fn[4], fn[6]].map(Number);
  if ([x, y, z, a].some(Number.isNaN)) return null;
  if (fn[1] === "rgb") {
    const channel = (n: number, percent: string | undefined) => Math.min(255, Math.max(0, percent ? (n * 255) / 100 : n));
    return { rgb: [channel(x, fn[3]), channel(y, fn[5]), channel(z, fn[7])], a };
  }
  const [s, l] = [Math.min(1, y / 100), Math.min(1, z / 100)];
  const part = (n: number) => {
    const k = (n + (((x % 360) + 360) % 360) / 30) % 12;
    return 255 * (l - s * Math.min(l, 1 - l) * Math.max(-1, Math.min(k - 3, 9 - k, 1)));
  };
  return { rgb: [part(0), part(8), part(4)], a };
}

const toLinear = (v: number) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
const fromLinear = (v: number) => (v <= 0.0031308 ? 12.92 * v : 1.055 * v ** (1 / 2.4) - 0.055);
const luminanceOf = (rgb: RGB) => {
  const [r, g, b] = rgb.map((c) => toLinear(c / 255));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};

/** Relative luminance (0 black … 1 white) of a CSS colour; null if unknown (system colours, var(), …). */
export function luminance(value: string): number | null {
  const c = readColor(value.replace(/\s*!important\s*$/i, ""));
  return c && c.a > 0 ? luminanceOf(c.rgb) : null;
}

const BACKGROUND = /(^|[;{\s])background(-color|-image)?\s*:/i;
const COLOR = /(^|[;{\s])color\s*:\s*([^;}]+)/gi;

/** A style attribute or <style> block that paints a background. */
export function setsBackground(css: string): boolean {
  return BACKGROUND.test(css);
}

/**
 * Text colours in a style that would be hard to read on a dark background
 * (luminance under 0.2). Colours it cannot read count as dark: in doubt the
 * reader is offered the sender's own colours.
 */
export function darkText(css: string): boolean {
  for (const m of css.matchAll(COLOR)) {
    const value = m[2].trim();
    if (/^(inherit|initial|unset|currentcolor|transparent)$/i.test(value)) continue;
    const l = luminance(value);
    if (l === null || l < 0.2) return true;
  }
  return false;
}

export interface MailLook {
  /** paints its own backgrounds */
  background: boolean;
  /** sets text colours made for a light page */
  darkText: boolean;
}

/** From the parts of a message that carry colour: style attributes, <style> blocks, bgcolor/background/<font color> attributes. */
export function mailLook(parts: { styles: string[]; bgAttributes: number; fontColors: string[] }): MailLook {
  return {
    background: parts.bgAttributes > 0 || parts.styles.some(setsBackground),
    darkText: parts.styles.some(darkText) || parts.fontColors.some((c) => {
      const l = luminance(c);
      return l === null || l < 0.2;
    }),
  };
}

/** A designed mail: its colours are rewritten for the dark theme, and it offers its original colours. */
export function isDesigned(look: MailLook): boolean {
  return look.background || look.darkText;
}

// ---------- colour spaces ----------

export interface OKLCH {
  l: number;
  c: number;
  h: number;
  /** alpha 0…1 */
  a: number;
}

function rgbToOklch([r, g, b]: RGB, a = 1): OKLCH {
  const [lr, lg, lb] = [r, g, b].map((x) => toLinear(x / 255));
  const l = Math.cbrt(0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb);
  const m = Math.cbrt(0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb);
  const s = Math.cbrt(0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb);
  const L = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
  const A = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
  const B = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
  const h = (Math.atan2(B, A) * 180) / Math.PI;
  return { l: L, c: Math.hypot(A, B), h: h < 0 ? h + 360 : h, a };
}

function oklchToRgbRaw({ l: L, c, h }: OKLCH): RGB {
  const A = c * Math.cos((h * Math.PI) / 180);
  const B = c * Math.sin((h * Math.PI) / 180);
  const l = (L + 0.3963377774 * A + 0.2158037573 * B) ** 3;
  const m = (L - 0.1055613458 * A - 0.0638541728 * B) ** 3;
  const s = (L - 0.0894841775 * A - 1.291485548 * B) ** 3;
  return [
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
  ].map((v) => fromLinear(v) * 255) as RGB;
}

/** Back to sRGB, lowering chroma until the colour fits the screen's gamut. */
function oklchToRgb(color: OKLCH): RGB {
  let c = color.c;
  for (let i = 0; i < 24; i++) {
    const rgb = oklchToRgbRaw({ ...color, c });
    if (rgb.every((v) => v >= -0.5 && v <= 255.5)) return rgb.map((v) => Math.round(Math.min(255, Math.max(0, v)))) as RGB;
    c *= 0.85;
  }
  return oklchToRgbRaw({ ...color, c: 0 }).map((v) => Math.round(Math.min(255, Math.max(0, v)))) as RGB;
}

/** WCAG contrast ratio of two opaque colours. */
export function contrast(x: OKLCH, y: OKLCH): number {
  const [a, b] = [x, y].map((o) => luminanceOf(oklchToRgb(o))).sort((p, q) => q - p);
  return (a + 0.05) / (b + 0.05);
}

/** A CSS colour token as OKLCH; null for what it cannot read (left as it is). */
export function parseColor(token: string): OKLCH | null {
  const c = readColor(token);
  return c && rgbToOklch(c.rgb, c.a);
}

function format(color: OKLCH): string {
  if (color.a === 0) return "transparent";
  const [r, g, b] = oklchToRgb(color);
  if (color.a < 1) return `rgba(${r},${g},${b},${+color.a.toFixed(3)})`;
  return "#" + [r, g, b].map((x) => x.toString(16).padStart(2, "0")).join("");
}

// ---------- the dark theme's mapping ----------

/** the card the mail sits on, and the text colour of the dark theme (app.css) */
const CARD: OKLCH = { l: 0.247, c: 0.006, h: 285, a: 1 };
const FG: OKLCH = { l: 0.9764, c: 0.0013, h: 285, a: 1 };
/** text is solved to this contrast against the card: above AAA, as a shaded cell may be a little lighter */
const TEXT_CONTRAST = 7.5;
/** no background gets lighter than this, so that any rewritten text still reads on it at 4.5:1 */
const LIGHTEST_TILE = 0.38;
/** from here a neutral background is the page's own ground (#f2f2f2 and lighter) */
const PAGE_GROUND = 0.955;

const mix = (a: number, b: number, t: number) => a + (b - a) * Math.min(1, Math.max(0, t));
/** greys, and the near-white blues mail uses as greys */
const neutral = (o: OKLCH) => o.c < 0.025 || (o.l > 0.8 && o.c < 0.055 && o.h >= 205 && o.h <= 285);

export type Role = "background" | "text" | "border";

/** A mail colour for the dark theme. */
export function mapColor(color: OKLCH, role: Role): OKLCH {
  if (color.a === 0) return color;
  const { l } = color;
  if (role === "background") {
    // the page around the content: the card itself, so the mail joins it
    if (neutral(color) && l >= PAGE_GROUND) return { ...color, a: 0 };
    if (l < 0.5) return { ...color, l: Math.min(LIGHTEST_TILE, Math.max(0.16, l * 0.8)) };
    // light grounds become dark ones; coloured tiles and buttons keep their hue
    let light = mix(LIGHTEST_TILE, CARD.l + 0.04, 2 * l - 1);
    if (!neutral(color)) light = Math.max(light, CARD.l + 0.1);
    return { ...color, l: light, c: neutral(color) ? Math.min(color.c, 0.01) : Math.min(color.c * 0.85, 0.12) };
  }
  if (role === "border") {
    if (l < 0.5) return { ...color, l: mix(0.45, 0.6, l * 2), c: Math.min(color.c, 0.1) };
    return { ...color, l: mix(0.42, 0.3, (l - 0.5) * 2), c: Math.min(color.c, 0.06) };
  }
  // text: as light as needed to read at 7.5:1 on the card, keeping hue and some chroma
  let out: OKLCH = l >= 0.62 ? { ...color } : { ...color, l: mix(0.62, FG.l, (0.62 - l) / 0.62) };
  out.c = Math.min(out.c, 0.14);
  for (let i = 0; i < 40 && contrast({ ...out, a: 1 }, CARD) < TEXT_CONTRAST; i++) out = { ...out, l: Math.min(1, out.l + 0.01) };
  return out;
}

const ROLE_OF: [RegExp, Role][] = [
  // -image: the stops of a gradient
  [/^background(-color|-image)?$/, "background"],
  [/^(color|-webkit-text-fill-color|caret-color)$/, "text"],
  [/^(border(-(top|right|bottom|left|block|inline)(-(start|end))?)?(-color)?|outline(-color)?|text-decoration(-color)?|column-rule(-color)?)$/, "border"],
];
const roleFor = (property: string): Role | null => ROLE_OF.find(([re]) => re.test(property))?.[1] ?? null;

/** colour tokens in a value: #hex, rgb(), hsl(), names; url(), var() and the rest are left untouched */
const TOKEN = /url\([^)]*\)|var\([^)]*\)|#[0-9a-f]{3,8}\b|(?:rgb|hsl)a?\([^)]*\)|\b[a-z]+\b/gi;

/** One declaration's value with its colours mapped for its property's role. */
export function mapValue(property: string, value: string): string {
  const role = roleFor(property.trim().toLowerCase());
  if (!role) return value;
  return value.replace(TOKEN, (tok) => {
    if (/^(url|var)\(/i.test(tok)) return tok;
    const c = parseColor(tok);
    return c ? format(mapColor(c, role)) : tok;
  });
}

/** Every colour declaration of a style attribute or a <style> block, rewritten for the dark theme. */
export function mapCss(css: string): string {
  return css.replace(/([a-z-]+)(\s*:\s*)([^;{}]+)/gi, (all, prop: string, sep: string, value: string) =>
    roleFor(prop.toLowerCase()) ? prop + sep + mapValue(prop, value) : all,
  );
}

/** A legacy colour attribute (bgcolor, <font color>, text, bordercolor). */
export function mapAttribute(name: string, value: string): string {
  const role: Role = name === "bgcolor" ? "background" : name === "bordercolor" ? "border" : "text";
  const c = parseColor(value);
  return c ? format(mapColor(c, role)) : value;
}
