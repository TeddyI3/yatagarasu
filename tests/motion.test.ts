import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { parseMotion, toSave } from "../src/lib/motion.ts";

test("what earlier versions saved keeps its meaning", () => {
  assert.equal(parseMotion("full"), "smooth"); // "macOS style"
  assert.equal(parseMotion("reduced"), "reduced");
  assert.equal(parseMotion("smooth"), "smooth");
  for (const none of [null, "", "fast"]) assert.equal(parseMotion(none), null);
});

test("only a choice that differs from the system's is remembered", () => {
  assert.equal(toSave("reduced", false), "reduced");
  assert.equal(toSave("smooth", true), "smooth");
  assert.equal(toSave("smooth", false), null);
  assert.equal(toSave("reduced", true), null);
});

test("durations and curves come from the tokens of app.css", () => {
  const files = readdirSync("src", { recursive: true, encoding: "utf8" }).filter((f) => /\.(svelte|css)$/.test(f));
  for (const f of files) {
    for (const [rule] of readFileSync(`src/${f}`, "utf8").matchAll(/^\s*(transition|animation):[^;]+;/gm)) {
      // what shows work in progress goes round at its own pace
      if (!rule.includes("infinite")) assert.match(rule, /var\(--(motion|enter)-/, `${f}: ${rule.trim()}`);
    }
  }
});
