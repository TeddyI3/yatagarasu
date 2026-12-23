import { test } from "node:test";
import assert from "node:assert/strict";
import { parseTarget } from "../src/lib/tray.ts";

test("what the tray and the notifications can ask for", () => {
  assert.deepEqual(parseTarget("inbox"), { to: "inbox" });
  assert.deepEqual(parseTarget("mail:acc-1:42"), { to: "mail", account: "acc-1", uid: 42 });
});

test("anything else is ignored", () => {
  for (const x of ["", "Inbox", "mail:", "mail:a:0", "mail:a:-1", "mail:a:1:2", "mail:../x:1", "toString", undefined, null, 3, {}]) assert.equal(parseTarget(x), null, String(x));
});
