import { test } from "node:test";
import assert from "node:assert/strict";
import { inkOn } from "../src/lib/ink.ts";
import { luminance } from "../src/lib/mailstyle.ts";

const contrast = (a: string, b: string) => {
  const [hi, lo] = [luminance(a)!, luminance(b)!].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};

test("text on any chosen colour can be read", () => {
  for (let r = 0; r <= 255; r += 15)
    for (let g = 0; g <= 255; g += 15)
      for (let b = 0; b <= 255; b += 15) {
        const c = "#" + [r, g, b].map((v) => v.toString(16).padStart(2, "0")).join("");
        assert.ok(contrast(inkOn(c), c) >= 4.5, `${inkOn(c)} on ${c}`);
      }
});

test("dark text on light colours, white on dark ones", () => {
  assert.equal(inkOn("#ffcc00"), "#000");
  assert.equal(inkOn("#ffffff"), "#000");
  assert.equal(inkOn("#5856d6"), "#fff");
  assert.equal(inkOn("#000000"), "#fff");
});
