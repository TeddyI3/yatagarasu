import { test } from "node:test";
import assert from "node:assert/strict";
import { aiReport, asksToSignIn, pickProvider, type ProviderStatus } from "../src/lib/aistate.ts";

const p = (id: string) => ({ id, name: id.toUpperCase(), command: id, sandbox: true, allow: [] });
const s = (id: string, state: ProviderStatus["state"], problem: string | null = null): ProviderStatus => ({ id, state, problem });

test("without providers the assistant is not configured, whatever the backend says", () => {
  assert.equal(aiReport([], null, null, null).state, "unconfigured");
  assert.equal(aiReport([], "gone", "gone", [s("gone", "available")]).state, "unconfigured");
});

test("nothing is called available before the backend has answered", () => {
  assert.equal(aiReport([p("a")], null, "a", null).state, "checking");
  // saved a moment ago: the answer at hand is about the old settings
  assert.equal(aiReport([p("a"), p("new")], "new", "a", [s("a", "available")]).state, "checking");
});

test("the state is the one of the provider the request goes to", () => {
  const all = [p("a"), p("b"), p("c")];
  const found = [s("a", "available"), s("b", "incomplete", "Empty command"), s("c", "unavailable", "Program “c” not found")];
  assert.equal(aiReport(all, null, "a", found).state, "available");
  assert.deepEqual(aiReport(all, "b", "a", found), { state: "incomplete", provider: all[1], problem: "Empty command" });
  assert.deepEqual(aiReport(all, null, "c", found), { state: "unavailable", provider: all[2], problem: "Program “c” not found" });
});

test("a provider removed in the settings gives way to the default, then to the first", () => {
  assert.equal(pickProvider([p("a"), p("b")], "gone", "b")?.id, "b");
  assert.equal(pickProvider([p("a"), p("b")], "gone", "gone too")?.id, "a");
  assert.equal(pickProvider([], "a", "a"), null);
});

test("a CLI that wants a sign-in is recognized, other errors are not", () => {
  for (const e of ["Error: not logged in. Please run login first.", "Please run /login", "401 Unauthorized", "Invalid API key", "Sign in with your browser", "Accedi per continuare"])
    assert.ok(asksToSignIn(e), e);
  for (const e of ["Program “llm” not found", "Timed out (10 minutes)", "The command exited with code 1:\nmodel not found", "port 4010 busy"])
    assert.ok(!asksToSignIn(e), e);
});
