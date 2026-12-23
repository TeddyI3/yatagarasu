import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { nextZoom, parseZoom, roomFor } from "../src/lib/zoom.ts";

test("only the sizes of the app are read back", () => {
  assert.equal(parseZoom("1.5"), 1.5);
  for (const bad of [null, "", "0", "50", "NaN", "1.33"]) assert.equal(parseZoom(bad), 1);
});

test("the zoom never leaves less than the smallest window", () => {
  const { minWidth, minHeight } = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8")).app.windows[0];
  assert.equal(roomFor(minWidth, minHeight), 1);
  assert.equal(roomFor(minWidth * 2, minHeight * 2), 2);
  for (const [w, h] of [[1320, 840], [1920, 700], [1000, 1200], [3840, 2160]]) {
    const z = roomFor(w, h);
    assert.ok(z <= 2 && w / z >= minWidth && h / z >= minHeight, `${w}×${h}: ${z}`);
  }
});

test("steps go up and down, also from a size in between", () => {
  assert.equal(nextZoom(1, 1), 1.1);
  assert.equal(nextZoom(1.4, 1), 1.5);
  assert.equal(nextZoom(1.4, -1), 1.25);
  assert.equal(nextZoom(2, 1), null);
  assert.equal(nextZoom(0.8, -1), null);
});
