import assert from "node:assert/strict";
import { test } from "node:test";
import { answerTheme, isDark, OPTIONS, parsePref } from "../src/lib/prefs.ts";

test("only known values are read back; without one, what the app did before", () => {
  assert.equal(parsePref("theme", "dark"), "dark");
  assert.equal(parsePref("undoSend", "10"), "10");
  for (const none of [null, "", "7", "toString"]) assert.equal(parsePref("undoSend", none), "0");
  assert.deepEqual(Object.values(OPTIONS).map((o) => o[0]), ["system", "compact", "open", "one", "0"]);
});

test("the theme follows the system until one is chosen", () => {
  assert.deepEqual([isDark("system", true), isDark("system", false)], [true, false]);
  assert.deepEqual([isDark("light", true), isDark("dark", false)], [false, true]);
});

test("an email that asks for the theme is told the app's", () => {
  const css = "@media (prefers-color-scheme: dark){a{color:red}} @media screen and (PREFERS-color-scheme:light){b{color:blue}}";
  assert.equal(answerTheme(css, true), "@media (min-width: 0px){a{color:red}} @media screen and (max-width: 0px){b{color:blue}}");
  assert.equal(answerTheme(css, false), "@media (max-width: 0px){a{color:red}} @media screen and (min-width: 0px){b{color:blue}}");
});
