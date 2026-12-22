// The dialog plugin replaces window.confirm and window.alert in the real window: confirm() returns
// a promise, which is always true in an `if`, and the app is not allowed to show the native box.
// Until 0.4.0 the warning about secrets and "Remove account" were skipped that way.
// Questions go through app.ask() (Confirm.svelte).
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const src = fileURLToPath(new URL("../src", import.meta.url));
const code = readdirSync(src, { recursive: true, encoding: "utf8" }).filter((f) => /\.(ts|svelte)$/.test(f));
/** confirm(…), window.confirm(…): not app.confirm(…), confirmLink(…), nor /\{prompt(_file)?\}/ */
const nativeDialog = /(?:\b(?:window|globalThis|self)\s*\.\s*|(?<![.\w$]|\\\{))(?:confirm|alert|prompt)\s*\(/;
const withoutComments = (s: string) => s.replace(/\/\*[\s\S]*?\*\/|<!--[\s\S]*?-->/g, "").replace(/(^|\s)\/\/.*$/gm, "$1");

test("the check sees the calls that matter", () => {
  for (const bad of ["if (confirm(q)) go();", "if (!window.confirm(t(\"x\"))) return;", "alert(1)", "const a = prompt(\"x\")"]) assert.match(bad, nativeDialog);
  for (const fine of ["app.ask({ title })", "confirmNoSecrets(text, what)", "this.confirm(x)", "app.link.prompt(1)", "/\\{prompt(_file)?\\}/.test(command)"]) assert.doesNotMatch(fine, nativeDialog);
});

test("no native confirm(), alert() or prompt() in the interface", () => {
  assert.ok(code.length > 30, "the sources were found");
  const found = code.filter((f) => nativeDialog.test(withoutComments(readFileSync(join(src, f), "utf8"))));
  assert.deepEqual(found, []);
});
