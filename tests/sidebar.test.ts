// Run with `npm test` (Node's own test runner, no dependencies).
import { test } from "node:test";
import assert from "node:assert/strict";
import { parseSidebar, toggleFolded, toggleMini, withScope, shortCount, type SidebarPrefs } from "../src/lib/sidebar.ts";

const empty: SidebarPrefs = { mini: false, folded: [], scope: null };

test("missing or broken saved values give the default layout", () => {
  for (const raw of [null, "", "not json", "42", "[]", '"x"', "null"]) {
    assert.deepEqual(parseSidebar(raw), empty, String(raw));
  }
});

test("saved values are restored, keeping only valid entries", () => {
  assert.deepEqual(parseSidebar('{"mini":true,"folded":["acc1","acc2"],"scope":"acc2"}'), { mini: true, folded: ["acc1", "acc2"], scope: "acc2" });
  assert.deepEqual(parseSidebar('{"mini":"yes","folded":["acc1",3,"",null,"acc1"],"scope":7}'), { mini: false, folded: ["acc1"], scope: null });
  assert.deepEqual(parseSidebar('{"folded":{"acc1":true}}'), empty);
});

test("a save and a reload give back the same layout", () => {
  const p: SidebarPrefs = { mini: true, folded: ["acc2"], scope: "acc1" };
  assert.deepEqual(parseSidebar(JSON.stringify(p)), p);
});

test("folding one account leaves the others as they are", () => {
  const all = ["acc1", "acc2", "acc3"];
  let p = toggleFolded(empty, "acc2", all);
  assert.deepEqual(p.folded, ["acc2"]);
  p = toggleFolded(p, "acc3", all);
  assert.deepEqual(p.folded, ["acc2", "acc3"]);
  p = toggleFolded(p, "acc2", all);
  assert.deepEqual(p.folded, ["acc3"]);
});

test("accounts that no longer exist are dropped when the layout changes", () => {
  const p = toggleFolded({ mini: false, folded: ["gone", "acc1"], scope: null }, "acc2", ["acc1", "acc2"]);
  assert.deepEqual(p.folded, ["acc1", "acc2"]);
});

test("switching to icon-only and back keeps the folded accounts", () => {
  const start: SidebarPrefs = { mini: false, folded: ["acc1"], scope: null };
  const mini = toggleMini(start);
  assert.equal(mini.mini, true);
  assert.deepEqual(mini.folded, ["acc1"]);
  assert.deepEqual(toggleMini(mini), start);
});

test("the window can be limited to one existing account, and back to all", () => {
  const all = ["acc1", "acc2"];
  const p = withScope(empty, "acc2", all);
  assert.equal(p.scope, "acc2");
  assert.equal(withScope(p, null, all).scope, null);
  assert.equal(withScope(p, "removed", all).scope, null, "an account that no longer exists means all");
  assert.deepEqual(withScope({ ...empty, folded: ["acc1"] }, "acc1", all).folded, ["acc1"], "folding is kept");
});

test("unread counts are capped on icons", () => {
  assert.equal(shortCount(7), "7");
  assert.equal(shortCount(99), "99");
  assert.equal(shortCount(100), "99+");
});
