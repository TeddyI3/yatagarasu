// Run with `npm test`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { NAMED, luminance, setsBackground, darkText, mailLook, isDesigned, parseColor, mapColor, mapCss, mapAttribute, contrast } from "../src/lib/mailstyle.ts";

test("colours are read in the usual CSS forms", () => {
  assert.equal(luminance("#000"), 0);
  assert.equal(luminance("#ffffff"), 1);
  assert.ok(Math.abs(luminance("rgb(128, 128, 128)")! - 0.2158) < 0.001);
  assert.equal(luminance("RGBA(255,255,255,0.5)"), 1);
  assert.equal(luminance("black !important"), 0);
  assert.equal(luminance("windowtext"), null, "system colours are unknown");
  assert.equal(luminance("var(--x)"), null);
});

test("named and hsl() colours are read like their hex form", () => {
  assert.equal(NAMED.size, 141, "every CSS name, without the 7 'grey' spellings");
  for (const [form, hex] of [
    ["ivory", "#fffff0"], ["DarkSlateGrey", "#2f4f4f"], ["tomato", "#ff6347"],
    ["hsl(210, 60%, 20%)", "#143352"], ["hsl(0 0% 10%)", "#1a1a1a"], ["hsl(-150deg 60% 20%)", "#143352"],
    ["rgb(100%, 0%, 0%)", "#ff0000"], ["rgb(0 87 184)", "#0057b8"],
  ]) {
    const [x, y] = [parseColor(form)!, parseColor(hex)!];
    assert.ok(x && Math.abs(x.l - y.l) < 0.005 && Math.abs(x.c - y.c) < 0.005, `${form} = ${hex}`);
  }
  assert.equal(parseColor("hsla(0, 0%, 0%, 25%)")!.a, 0.25);
  assert.equal(parseColor("solid"), null);
  assert.equal(parseColor("hsl(var(--h), 50%, 50%)"), null);
});

test("backgrounds are found in styles", () => {
  assert.ok(setsBackground("background:#f4f4f4"));
  assert.ok(setsBackground("padding:0; background-color: white"));
  assert.ok(setsBackground("td { background-image: url(x) }"));
  assert.ok(!setsBackground("border-left: 2px solid #ccc; color: #666"));
});

test("dark text colours are found; light, inherited and missing ones are not", () => {
  assert.ok(darkText("color:#000"));
  assert.ok(darkText("font-size:13px; color: rgb(34,34,34)"));
  assert.ok(darkText("span.EmailStyle17 { color: windowtext }"), "unknown colours count as dark");
  assert.ok(!darkText("color:#888"), "mid grey stays readable on dark");
  assert.ok(!darkText("color: inherit"));
  assert.ok(!darkText("background-color:#000"), "a background is not a text colour");
  assert.ok(!darkText("margin:0"));
});

test("a message written by a person is not designed; a newsletter is", () => {
  assert.equal(isDesigned(mailLook({ styles: ["margin:0", "color:#888"], bgAttributes: 0, fontColors: [] })), false);
  assert.equal(isDesigned(mailLook({ styles: ["background:#f4f4f4"], bgAttributes: 2, fontColors: [] })), true);
  assert.equal(isDesigned(mailLook({ styles: [], bgAttributes: 0, fontColors: ["#000000"] })), true);
});

const card = { l: 0.247, c: 0.006, h: 285, a: 1 };

test("the page's white ground becomes the card, inner tiles stay shaded", () => {
  assert.equal(mapColor(parseColor("#ffffff")!, "background").a, 0, "white: transparent, the card shows");
  assert.equal(mapColor(parseColor("#f4f4f4")!, "background").a, 0);
  const tile = mapColor(parseColor("#e6e6e6")!, "background");
  assert.ok(tile.a === 1 && tile.l < 0.45 && tile.l > card.l, `grey tile darkened: ${tile.l}`);
});

test("coloured backgrounds darken and keep their hue", () => {
  const orange = parseColor("#e4572e")!;
  const out = mapColor(orange, "background");
  assert.ok(out.l < orange.l && out.l >= card.l + 0.1);
  assert.ok(Math.abs(out.h - orange.h) < 1, "same hue");
});

test("text reads at 7.5:1 on the card, whatever it was", () => {
  for (const c of ["#000", "#222", "#444", "#e4572e", "#0057b8", "#888", "#fff"]) {
    const out = mapColor(parseColor(c)!, "text");
    assert.ok(contrast({ ...out, a: 1 }, card) >= 7.5, `${c} → ${contrast(out, card).toFixed(2)}`);
  }
});

test("any text reads on any background of the dark theme, whatever the sender paired", () => {
  const steps = ["00", "33", "80", "cc", "f0", "ff"];
  const colours = steps.flatMap((r) => steps.flatMap((g) => steps.map((b) => `#${r}${g}${b}`)));
  const texts = colours.map((c) => mapColor(parseColor(c)!, "text"));
  const grounds = colours.map((c) => mapColor(parseColor(c)!, "background")).filter((g) => g.a === 1);
  // the text with the least contrast on the card is also the weakest on a tile
  const weakest = texts.reduce((a, b) => (contrast(a, card) <= contrast(b, card) ? a : b));
  for (const g of grounds) assert.ok(contrast(weakest, g) >= 4.5, `${contrast(weakest, g).toFixed(2)} on ${JSON.stringify(g)}`);
});

test("light grounds darken in every form a mail can write them", () => {
  assert.equal(mapCss("background:ivory"), "background:transparent");
  assert.ok(!mapCss("background: lightyellow").includes("lightyellow"));
  assert.ok(!mapCss("background-color:hsl(48, 100%, 80%)").includes("hsl"));
  const gradient = mapCss("background-image: linear-gradient(to right, #ffffff, #eeeeee), url(a.png)");
  assert.ok(!gradient.includes("#ffffff") && !gradient.includes("#eeeeee"), gradient);
  assert.ok(gradient.includes("linear-gradient(to right,") && gradient.includes("url(a.png)"), gradient);
});

test("styles are rewritten colour by colour, the rest untouched", () => {
  const css = "font-family:Georgia; color:#222 !important; background:#ffffff url(x.png) no-repeat; border:1px solid #ddd; padding:4px";
  const out = mapCss(css);
  assert.ok(out.startsWith("font-family:Georgia;"));
  assert.ok(out.includes("!important"));
  assert.ok(out.includes("url(x.png)") && out.includes("no-repeat") && out.includes("padding:4px"));
  assert.ok(!out.includes("#222") && !out.includes("#ffffff") && !out.includes("#ddd"));
  assert.ok(out.includes("background:transparent url(x.png)"));
});

test("<style> blocks and legacy attributes are mapped too", () => {
  assert.ok(!mapCss("a:link { color: #0563c1 } .x{background-color:#fff}").includes("#0563c1"));
  assert.equal(mapAttribute("bgcolor", "#FFFFFF"), "transparent");
  assert.notEqual(mapAttribute("color", "#000000"), "#000000");
  assert.equal(mapAttribute("color", "windowtext"), "windowtext", "unknown colours stay");
  assert.equal(mapCss("color: var(--brand)"), "color: var(--brand)");
});
