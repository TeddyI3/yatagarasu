// Run with `npm test`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { HeldSuper, pressOf, type KeyPress } from "../src/lib/keys.ts";

const key = (k: string, mods: Partial<KeyPress> = {}): KeyPress => ({ key: k, ctrlKey: false, altKey: false, metaKey: false, ...mods });

test("a modifier pressed on its own is never for the app", () => {
  for (const k of ["Alt", "AltGraph", "Super", "Meta", "OS", "Control", "Shift", "CapsLock"]) {
    assert.equal(pressOf(key(k), false), null, k);
    assert.equal(pressOf(key(k), true), null, `${k} on a Mac`);
  }
  assert.equal(pressOf(key("Alt", { altKey: true }), false), null);
});

test("the shortcuts keep working: plain keys and Ctrl", () => {
  assert.equal(pressOf(key("e"), false), "plain");
  assert.equal(pressOf(key("Delete"), false), "plain");
  assert.equal(pressOf(key("k", { ctrlKey: true }), false), "command");
  assert.equal(pressOf(key("Escape"), false), "plain");
});

test("combinations with Alt or Super belong to the window manager", () => {
  assert.equal(pressOf(key("e", { altKey: true }), false), null, "Alt+E does not archive");
  assert.equal(pressOf(key("Delete", { altKey: true }), false), null);
  assert.equal(pressOf(key("k", { ctrlKey: true, altKey: true }), false), null, "Ctrl+Alt is AltGr on some systems");
  assert.equal(pressOf(key("r", { metaKey: true }), false), null, "Super reported as Meta");
  assert.equal(pressOf(key("e"), false, true), null, "WebKitGTK: a plain E, but Super is down");
});

test("on a Mac the command key runs the shortcuts, Option does not", () => {
  assert.equal(pressOf(key("k", { metaKey: true }), true, true), "command");
  assert.equal(pressOf(key("k", { ctrlKey: true }), true), "command");
  assert.equal(pressOf(key("e", { altKey: true }), true), null);
});

test("Super is followed from press to release", () => {
  const s = new HeldSuper();
  assert.equal(s.held(0), false);
  s.see("keydown", "Super", 100);
  s.see("keydown", "e", 150);
  assert.equal(s.held(200), true, "other keys do not change it");
  s.see("keyup", "e", 250);
  s.see("keyup", "Super", 300);
  assert.equal(s.held(301), false);
});

test("a release that never arrives does not switch the shortcuts off for good", () => {
  const s = new HeldSuper();
  s.see("keydown", "Super", 1000);
  assert.equal(s.held(1000 + HeldSuper.FORGET), false, "forgotten after a while");
  s.see("keydown", "Super", 9000);
  s.forget();
  assert.equal(s.held(9001), false, "and when the window loses the focus");
});

test("Shift+Tab, which WebKitGTK does not name, is a key for the app", () => {
  const back = { key: "Unidentified", code: "Tab", ctrlKey: false, altKey: false, metaKey: false };
  assert.equal(pressOf(back, false), "plain");
  assert.equal(pressOf({ ...back, altKey: true }, false), null, "Alt+Shift+Tab is the window manager's");
  assert.equal(pressOf({ ...back, code: "Fn" }, false), null);
});
