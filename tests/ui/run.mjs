// The interface, tried in the engine the app uses on Linux: npm run test:ui
// (one test: node --test-name-pattern="secret" tests/ui/run.mjs)
//
// A failed test leaves the window it saw in tests/ui/out/failed/.
import assert from "node:assert/strict";
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { after, before, describe, it } from "node:test";
import { bench, missing, out } from "./bench.mjs";
import { KEY } from "./driver.mjs";
import { cut, decode, edgeless, faint, fields, lightAreas, nameless, outside, texts, tiny, toggles, tooSmall } from "./probes.mjs";
import { read, scenes } from "./scenes.mjs";

const absent = missing();
const WINDOWS = 4; // of each theme, used in parallel
let desk;

/** A test in a window of the given theme, together with others. It fails also if the page had an error. */
const ui = (name, theme, run) =>
  it(`${name} (${theme})`, async () => {
    const b = await desk.take(theme);
    try {
      await run(b, theme);
      assert.deepEqual(await b.js(() => window.__errors), [], "errors in the page");
    } catch (e) {
      mkdirSync(out + "failed", { recursive: true });
      writeFileSync(`${out}failed/${name.replace(/[^\w]+/g, "-")}-${theme}.png`, await b.shot());
      throw e;
    } finally {
      await b.resize(1320, 840);
      desk.give(b);
    }
  });

/** what the app asked the backend for, without the arguments nobody looks at */
const calls = async (b, name) => (await b.js(() => window.__calls)).filter(([n]) => n === name).map(([, args]) => args);
const text = (b, css) => b.js((s) => document.querySelector(s)?.innerText ?? null, css);
const there = (b, css) => b.js((s) => !!document.querySelector(s)?.checkVisibility(), css);
const appears = (b, css) => b.until((s) => document.querySelector(s)?.checkVisibility(), css);
const goes = (b, css) => b.until((s) => !document.querySelector(s), css);
/** clicks a button by its name, as a person finds it */
const press = async (b, name, inside = "body") => {
  await b.until((wanted, within) => {
    document.querySelectorAll("[data-test]").forEach((e) => delete e.dataset.test);
    const e = [...document.querySelectorAll(`:is(${within}) :is(button, [role=menuitem])`)].find((x) => x.checkVisibility() && !x.disabled && (x.getAttribute("aria-label") || x.innerText).trim().split("\n")[0] === wanted);
    if (!e) return false;
    e.dataset.test = "1";
    e.scrollIntoView({ block: "nearest" });
    return true;
  }, name, inside);
  await b.click("[data-test]");
};
const ctrl = (b, key) => b.keys(KEY.ctrl, key);
/** Writes in a field without the keys: with many windows the driver loses Shift, and "@" becomes "2". */
const fill = (b, css, value) => b.js((s, v) => {
  const field = document.querySelector(s);
  field.focus();
  field.value = v;
  field.dispatchEvent(new Event("input", { bubbles: true }));
}, css, value);
const compose = async (b, to) => {
  await ctrl(b, "n");
  await appears(b, "[role=dialog] .frow");
  await b.settle();
  if (to) await fill(b, ".frow input", to);
};
const settings = async (b, tab) => {
  await ctrl(b, ",");
  await appears(b, ".segmented");
  await b.settle();
  if (tab) await press(b, tab, ".segmented");
  await b.settle();
};
const toCalendar = async (b, event) => {
  await ctrl(b, "2");
  await b.until(() => document.querySelectorAll(".block").length > 2);
  await b.settle(); // it scrolls to the hour of now
  if (!event) return;
  await b.until((title) => {
    document.querySelectorAll("[data-test]").forEach((e) => delete e.dataset.test);
    const e = [...document.querySelectorAll(".block")].find((x) => x.innerText.includes(title));
    e?.scrollIntoView({ block: "center" });
    return e && (e.dataset.test = "1");
  }, event);
  await b.click("[data-test]");
  await appears(b, ".popover");
};
const focused = (b) => b.js(() => {
  const e = document.activeElement;
  return e.getAttribute("aria-label") || e.innerText?.trim().split("\n")[0] || e.className;
});

const skip = absent ? `not installed: ${absent}` : false;
before(async () => {
  if (skip) return;
  rmSync(out + "failed", { recursive: true, force: true });
  desk = await bench({ dark: WINDOWS, light: WINDOWS });
});
after(() => desk?.stop());

describe("the interface", { concurrency: WINDOWS * 2, skip }, () => {
  // ---------- every screen ----------
  for (const [name, scene] of Object.entries(scenes)) {
    const show = async (b, lang, size = scene.size) => {
      if (size) await b.resize(...size);
      await b.load(`${scene.load ?? ""}&lang=${lang}`);
      await scene.run?.(b);
      await b.settle();
    };
    for (const theme of ["dark", "light"]) {
      ui(`${name}: readable, named, whole, easy to hit`, theme, async (b) => {
        await show(b, "en");
        const all = await b.js(texts);
        assert.ok(all.length > 2, "there is text to look at");
        // the light theme and "Original colors" leave an email as its sender made it
        const ours = all.filter((r) => !r.mail || (theme === "dark" && name !== "mail-original-colors"));
        assert.deepEqual(ours.filter((r) => r.ratio < r.needs), [], "text too weak");
        assert.deepEqual(await b.js(tiny), [], "text too small");
        assert.deepEqual(await b.js(nameless), [], "controls without a name");
        assert.deepEqual(await b.js(cut), [], "text cut");
        assert.deepEqual(await b.js(tooSmall), [], "small and close to another one");
        const boxes = await b.js(toggles);
        const edges = await b.js(fields);
        const image = boxes.length || edges.length ? decode(await b.shot()) : null;
        assert.deepEqual(faint(image, boxes), [], "boxes that can hardly be seen");
        assert.deepEqual(edgeless(image, edges), [], "fields without an edge");
      });
    }
    ui(`${name}: Italian fits`, "dark", async (b) => {
      await show(b, "it");
      assert.deepEqual(await b.js(cut), []);
    });
    ui(`${name}: fits in the smallest window`, "light", async (b) => {
      await show(b, "it", [940, 560]);
      assert.deepEqual(await b.js(cut), [], "text cut");
      assert.deepEqual(await b.js(outside), [], "out of the window");
      assert.deepEqual(await b.js(tooSmall), [], "small and close to another one");
    });
  }

  // ---------- email in the theme of the app (issue #9) ----------
  const kinds = ["person", "newsletter", "outlook", "darkmail", "named", "hsl", "gradient", "windowtext", "bodyonly", "bodydark", "owndark", "tiles", "scheme", "schemeforced", "schemedark"];
  const mailTexts = async (b) => (await b.js(texts)).filter((r) => r.mail);
  for (const kind of kinds) {
    ui(`mail ${kind}: no white, readable, fits`, "dark", async (b) => {
      await b.load(`accounts=1&body=${kind}`);
      await read()(b);
      await b.settle();
      assert.deepEqual(lightAreas(decode(await b.shot()), await b.js(() => document.querySelector(".island.reader").getBoundingClientRect().toJSON())), [], "light areas");
      const rows = await mailTexts(b);
      assert.ok(rows.length, "the message is there");
      assert.deepEqual(rows.filter((r) => r.ratio < r.needs), [], "text too weak");
      const page = await b.js(() => {
        const { documentElement: d } = document.querySelector(".reader iframe").contentDocument;
        return { sideways: d.scrollWidth - d.clientWidth, hidden: d.scrollHeight - d.clientHeight };
      });
      assert.deepEqual(page, { sideways: 0, hidden: 0 });
    });
  }
  for (const kind of ["person", "outlook", "darkmail", "windowtext", "bodyonly", "bodydark"]) {
    ui(`mail ${kind}: readable`, "light", async (b) => {
      await b.load(`accounts=1&body=${kind}`);
      await read()(b);
      await b.settle();
      assert.deepEqual((await mailTexts(b)).filter((r) => r.ratio < r.needs), []);
    });
  }
  ui("a mail that declares the dark theme gets no dark sheet", "light", async (b) => {
    await b.load("accounts=1&body=schemedark");
    await read()(b);
    await b.settle();
    const [x, y] = await b.js(() => {
      const r = document.querySelector(".reader iframe").getBoundingClientRect();
      return [Math.round(r.right - 4), Math.round(r.y + 4)];
    });
    assert.ok(decode(await b.shot()).at(x, y).every((v) => v > 240), "the card shows through");
  });
  for (const theme of ["dark", "light"]) {
    ui("an email is on the card of the app, with no edge around it", theme, async (b) => {
      await b.load("accounts=1");
      await read()(b);
      await b.settle();
      const at = await b.js(() => {
        const r = document.querySelector(".reader iframe").getBoundingClientRect();
        return { inside: [r.right - 4, r.y + 60], outside: [r.right + 6, r.y + 60] };
      });
      const image = decode(await b.shot());
      assert.deepEqual(image.at(...at.inside.map(Math.round)), image.at(...at.outside.map(Math.round)));
    });
  }
  ui("no white sheet while the images inside an email arrive", "dark", async (b) => {
    await b.load("accounts=1&inline=slow");
    await b.click(".list .item");
    await appears(b, ".reader iframe");
    await b.wait(200);
    assert.deepEqual(lightAreas(decode(await b.shot()), await b.js(() => document.querySelector(".island.reader").getBoundingClientRect().toJSON())), []);
  });
  for (const [kind, tall] of [["vh", 150], ["full", 80], ["absolute", 340]]) {
    ui(`the frame is as tall as the email, and stays so: ${kind}`, "dark", async (b) => {
      await b.load(`accounts=1&body=${kind}`);
      await read()(b);
      const height = () => b.js(() => document.querySelector(".reader iframe").offsetHeight);
      await b.wait(150);
      const first = await height();
      assert.ok(Math.abs(first - tall) < 30, `${first} px`);
      await b.wait(300);
      assert.equal(await height(), first);
      // a shorter one after it: the frame shrinks
      await b.click(".list .item:nth-of-type(3)");
      await b.until(() => /Second round/.test(document.querySelector(".reader iframe")?.contentDocument?.body?.innerText ?? ""));
      await b.wait(150);
      assert.ok((await height()) < 80, `${await height()} px`);
    });
  }
  ui("a wide newsletter keeps the same margin on both sides", "light", async (b) => {
    await b.load("accounts=1&body=newsletter");
    await read()(b);
    await b.settle();
    const [left, right] = await b.js(() => {
      const d = document.querySelector(".reader iframe").contentDocument;
      const r = d.querySelector("table table").getBoundingClientRect();
      return [r.left, d.documentElement.clientWidth - r.right];
    });
    assert.ok(Math.abs(left - right) < 2, `${left} and ${right}`);
  });
  ui("“Original colors” shows the sender's, and goes back", "dark", async (b) => {
    await b.load("accounts=1&body=newsletter");
    await read()(b);
    const title = () => b.js(() => {
      const d = document.querySelector(".reader iframe").contentDocument;
      return d.querySelector("h1") && d.defaultView.getComputedStyle(d.querySelector("h1")).color;
    });
    const mapped = await title();
    // the conversation above the message is still sliding in, and would move the button from under the pointer
    await b.settle();
    await press(b, "Original colors", ".reader");
    await b.until(() => {
      const d = document.querySelector(".reader iframe").contentDocument;
      return d.querySelector("h1") && d.defaultView.getComputedStyle(d.querySelector("h1")).color === "rgb(26, 26, 26)";
    });
    await press(b, "Match theme", ".reader");
    await b.until((color) => {
      const d = document.querySelector(".reader iframe").contentDocument;
      return d.querySelector("h1") && d.defaultView.getComputedStyle(d.querySelector("h1")).color === color;
    }, mapped);
  });
  ui("a PDF is printed on light paper", "dark", async (b) => {
    await b.load("accounts=1&body=newsletter");
    await read()(b);
    // the page to print is there only until the backend has printed it
    await b.js(() => {
      const { invoke } = window.__TAURI_INTERNALS__;
      window.__TAURI_INTERNALS__.invoke = (name, args) => (name === "export_pdf" ? new Promise(() => (window.__printing = true)) : invoke(name, args));
    });
    await ctrl(b, "p");
    await b.until(() => window.__printing);
    const sheet = await b.js(() => {
      const frame = document.querySelector("#print-root iframe");
      const d = frame.contentDocument, style = (e) => d.defaultView.getComputedStyle(e);
      return { paper: getComputedStyle(frame).backgroundColor, scheme: style(d.documentElement).colorScheme, title: style(d.querySelector("h1")).color, header: getComputedStyle(document.querySelector("#print-root h1")).color };
    });
    assert.deepEqual(sheet, { paper: "rgb(255, 255, 255)", scheme: "light", title: "rgb(26, 26, 26)", header: "rgb(29, 29, 31)" });
  });

  // ---------- one way to the assistant, and the keys of the window manager (issue #10) ----------
  ui("the assistant has one entry, in the toolbar of the message", "light", async (b) => {
    await b.load();
    await read()(b);
    const entries = () => b.js(() => [...document.querySelectorAll("button, a, [role=button]")].filter((e) => e.checkVisibility() && /assistant/i.test((e.getAttribute("aria-label") ?? "") + e.innerText)).map((e) => !!e.closest(".reader header")));
    assert.deepEqual(await entries(), [true]);
    await press(b, "Assistant", ".reader header");
    await appears(b, ".panel");
    await press(b, "Assistant", ".reader header");
    await goes(b, ".panel");
    await ctrl(b, "j");
    await appears(b, ".panel");
  });
  ui("the shortcuts of the app still work", "dark", async (b) => {
    await b.load("accounts=1");
    await read(3)(b);
    await b.keys("l");
    assert.deepEqual((await calls(b, "set_flag")).at(-1), { account: "acc1", folder: "INBOX", uid: 998, flag: "flagged", on: true });
    await b.keys("e");
    await b.until(() => window.__calls.some(([name]) => name === "move_message"));
    assert.deepEqual((await calls(b, "move_message")).map((c) => [c.uid, c.target]), [[998, "Archive"]]);
    for (const [key, opens] of [["k", ".palette"], ["n", "[role=dialog] .frow"], [",", ".segmented"]]) {
      await ctrl(b, key);
      await appears(b, opens);
      await b.settle();
      await b.keys(KEY.esc);
      await goes(b, opens);
    }
  });
  // ---------- the assistant says what it can do (issue #11) ----------
  const openAssistant = async (b) => {
    await ctrl(b, "j");
    await appears(b, ".panel .setup h2, .panel .chip, .panel .hint");
  };
  for (const [state, load, title, problem, buttons] of [
    ["not set up", "ai=none", "The assistant is not set up", null, ["Set up the assistant"]],
    ["incomplete", "ai=empty", "My model is not set up completely", "Empty command", ["Open the AI settings"]],
    ["without its program", "ai=missing", "llm cannot be used now", "Program “llm” not found", ["Check again", "Open the AI settings"]],
    ["without isolation", "sandbox=0", "Claude Code cannot be used now", /bubblewrap/, ["Check again", "Open the AI settings"]],
  ]) {
    ui(`assistant ${state}: says it, and leads to the settings`, "dark", async (b) => {
      await b.load(load);
      await read()(b);
      await openAssistant(b);
      assert.equal(await text(b, ".panel h2"), title);
      if (problem) assert.match(await text(b, ".panel .problem"), new RegExp(problem));
      assert.deepEqual(await b.js(() => [...document.querySelectorAll(".panel .setup button")].map((e) => e.innerText.trim())), buttons);
      // no chat that could not answer
      assert.equal(await there(b, ".panel textarea"), false);
      assert.equal(await there(b, ".panel .chip"), false);
      await press(b, buttons.at(-1), ".panel");
      await appears(b, "[role=dialog] .segmented");
      assert.equal(await text(b, ".segmented [aria-current]"), "Assistant");
      assert.deepEqual(await calls(b, "ai_run"), []);
    });
  }
  ui("assistant available: answers", "dark", async (b) => {
    await b.load();
    await read()(b);
    await openAssistant(b);
    await press(b, "Summarize", ".panel");
    await appears(b, ".panel .card .actions");
    assert.match(await text(b, ".panel .card .text"), /lunch on Thursday/);
    assert.equal((await calls(b, "ai_run"))[0].providerId ?? "claude", "claude");
  });
  ui("a program installed meanwhile is found with “Check again”", "light", async (b) => {
    await b.load("ai=missing");
    await read()(b);
    await openAssistant(b);
    await b.js(() => window.__mock.installed.add("llm"));
    await press(b, "Check again", ".panel");
    await appears(b, ".panel .chip");
    assert.equal(await there(b, ".panel .setup"), false);
  });
  ui("a failed request: why, again, or the settings", "light", async (b) => {
    await b.load("ai=error");
    await read()(b);
    await openAssistant(b);
    await press(b, "Summarize", ".panel");
    await appears(b, ".panel .card .error");
    // in words, and the text of the program only on request
    assert.match(await text(b, ".panel .card"), /stopped with an error[\s\S]*press “Test”/);
    assert.doesNotMatch(await text(b, ".panel .card"), /not logged in/);
    await b.click(".panel .card summary");
    await b.until(() => /not logged in/.test(document.querySelector(".panel .card").innerText));
    await press(b, "Try again", ".panel .card");
    await b.until(() => window.__calls.filter(([name]) => name === "ai_run").length === 2);
    await appears(b, ".panel .card .actions");
    assert.equal(await b.js(() => document.querySelectorAll(".panel .card").length), 1, "the same card is used again");
    await press(b, "AI settings", ".panel .card");
    await appears(b, ".segmented");
  });
  ui("the composer and “Sort with AI” lead there too", "dark", async (b) => {
    await b.load("ai=none");
    await compose(b);
    await press(b, "Write with AI", "[role=dialog]");
    await b.until(() => /No AI is set up yet/.test(document.querySelector("[role=dialog] .ai-bar").innerText));
    await press(b, "Set up…", "[role=dialog]");
    await appears(b, ".segmented");
    await b.keys(KEY.esc);
    await goes(b, ".segmented");
    // Esc closes the line about the AI, then the message
    await b.keys(KEY.esc);
    await b.until(() => !document.querySelector("[role=dialog] .line"));
    await b.keys(KEY.esc);
    await goes(b, "[role=dialog]");
    await press(b, "Sort with AI", ".list");
    await appears(b, ".panel h2");
    assert.equal(await text(b, ".panel h2"), "The assistant is not set up");
  });
  ui("a provider is added, tested, saved, and then used", "light", async (b) => {
    await b.load("ai=none");
    await settings(b, "Assistant");
    await press(b, "Ollama", ".detected");
    assert.equal(await text(b, ".provider .state"), "Not saved yet");
    await press(b, "Test", ".provider");
    await b.until(() => /It works/.test(document.querySelector(".provider .test")?.innerText ?? ""));
    const { settings: saved } = (await calls(b, "save_ai_settings"))[0];
    assert.deepEqual([saved.providers.map((p) => p.id), saved.defaultProvider], [["ollama"], "ollama"]);
    assert.equal(await text(b, ".provider .state"), "Available");
    await press(b, "Save", "[role=dialog]");
    await goes(b, "[role=dialog]");
    await read()(b);
    await openAssistant(b);
    await press(b, "Summarize", ".panel");
    await appears(b, ".panel .card .text");
    assert.equal(await text(b, ".panel .only"), "Ollama");
  });
  // ---------- services with a key (issue #13) ----------
  for (const [state, load, problem, buttons] of [
    ["whose key is missing", "ai=service&key=none", /API key is missing/, ["Open the AI settings"]],
    ["whose key is refused", "ai=service&key=bad", /did not accept the API key/, ["Open the AI settings", "Check again"]],
    ["that cannot be reached", "ai=service&net=0", /Cannot reach/, ["Check again", "Open the AI settings"]],
  ]) {
    ui(`a service ${state}: said before any request`, "light", async (b) => {
      await b.load(load);
      await read()(b);
      await openAssistant(b);
      assert.match(await text(b, ".panel .problem"), problem);
      assert.deepEqual(await b.js(() => [...document.querySelectorAll(".panel .setup button")].map((e) => e.innerText.trim())), buttons);
      assert.equal(await there(b, ".panel textarea"), false);
      assert.deepEqual(await calls(b, "ai_run"), []);
    });
  }
  ui("a service that works answers without any program, and one back online is found", "dark", async (b) => {
    await b.load("ai=service&cli=none&net=0");
    await read()(b);
    await openAssistant(b);
    await b.js(() => void (window.__mock.online = true));
    await press(b, "Check again", ".panel");
    await appears(b, ".panel .chip");
    await press(b, "Summarize", ".panel");
    await appears(b, ".panel .card .actions");
    assert.match(await text(b, ".panel .card .text"), /lunch on Thursday/);
    assert.equal((await calls(b, "ai_run"))[0].providerId, "openai");
  });
  ui("another provider goes on with the same conversation", "light", async (b) => {
    await b.load("ai=service");
    await read()(b);
    await openAssistant(b);
    const question = async (q, n) => {
      await fill(b, ".panel textarea", q);
      await press(b, "Send", ".panel");
      await b.until((k) => document.querySelectorAll(".panel .card .actions").length === k, n);
    };
    await question("When is it?", 1);
    await b.js(() => {
      const s = document.querySelector(".panel select");
      s.value = "claude";
      s.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await question("And where?", 2);
    const asked = await calls(b, "ai_run");
    assert.deepEqual(asked.map((c) => c.providerId), ["openai", "claude"]);
    assert.match(asked[1].prompt, /Question: When is it\?\nAnswer: Mara asks/);
  });
  ui("a service is added: key, model, test, and the key is not shown again", "dark", async (b) => {
    await b.load("ai=none&cli=none");
    await settings(b, "Assistant");
    await press(b, "Add provider", "[role=dialog]");
    await press(b, "OpenAI", ".menu");
    // only the fields it needs
    assert.deepEqual(await b.js(() => [...document.querySelectorAll(".provider :is(input, select)")].map((e) => e.getAttribute("aria-label"))), ["Use OpenAI by default", "Name", "API key", "Model"]);
    assert.equal(await b.js(() => [...document.querySelectorAll(".provider button")].find((e) => e.innerText.trim() === "Test").disabled), true);
    await fill(b, ".provider input[type=password]", "sk-typed");
    await press(b, "Load models", ".provider");
    await appears(b, ".provider select");
    await b.js(() => {
      const s = document.querySelector(".provider select");
      s.value = "gpt-mock";
      s.dispatchEvent(new Event("change", { bubbles: true }));
    });
    assert.equal(await b.js(() => document.querySelector(".provider input[type=password]").value), "");
    await press(b, "Test", ".provider");
    await b.until(() => /It works/.test(document.querySelector(".provider .test")?.innerText ?? ""));
    await b.until(() => document.querySelector(".provider .state").innerText === "Connected");
    const saves = (await calls(b, "save_ai_settings")).map((c) => c.settings);
    assert.deepEqual(saves.map((s) => s.keys), [{ openai: "sk-typed" }, {}]);
    assert.ok(!JSON.stringify(saves[0].providers).includes("sk-typed"));
    assert.equal(saves[1].providers[0].model, "gpt-mock");
    // nothing left to save
    await b.keys(KEY.esc);
    await goes(b, "[role=dialog]");
  });
  ui("a key can be replaced, forgotten, and does not follow the provider to another address", "light", async (b) => {
    await b.load("ai=service&key=bad");
    await settings(b, "Assistant");
    await b.until(() => document.querySelector(".provider .state").innerText === "Key not accepted");
    await fill(b, ".provider input[type=password]", "sk-better");
    assert.equal(await text(b, ".provider .state"), "Not saved yet");
    await press(b, "Test", ".provider");
    await b.until(() => document.querySelector(".provider .state").innerText === "Connected");
    await press(b, "Forget key", ".provider");
    await press(b, "Save", "[role=dialog] footer");
    await goes(b, "[role=dialog]");
    assert.deepEqual((await calls(b, "save_ai_settings")).map((c) => c.settings.keys), [{ openai: "sk-better" }, { openai: "" }]);
    assert.deepEqual(await b.js(() => window.__mock.keys), {});
    // the other provider was not touched
    assert.deepEqual(await b.js(() => window.__mock.config.providers.map((p) => p.id)), ["openai", "claude"]);
  });
  ui("a compatible service asks for its address, and needs no key", "dark", async (b) => {
    await b.load("ai=none&cli=none");
    await settings(b, "Assistant");
    await press(b, "Add provider", "[role=dialog]");
    await press(b, "OpenAI-compatible", ".menu");
    await fill(b, ".provider input[aria-label=Address]", "http://localhost:11434/v1");
    await fill(b, ".provider input[aria-label=Model]", "gone");
    await press(b, "Test", ".provider");
    await b.until(() => document.querySelector(".provider .state").innerText === "Model not available");
    await fill(b, ".provider input[aria-label=Model]", "local");
    await press(b, "Test", ".provider");
    await b.until(() => document.querySelector(".provider .state").innerText === "Connected");
  });
  ui("the settings tell the state of each provider, and ask before losing changes", "dark", async (b) => {
    await b.load("ai=missing");
    await settings(b, "Assistant");
    assert.deepEqual(await b.js(() => [...document.querySelectorAll(".provider")].map((e) => [e.querySelector(".state").innerText, e.querySelector(".problem").innerText])), [["Not available", "Program “llm” not found"]]);
    await press(b, "Remove llm", ".provider");
    await b.keys(KEY.esc);
    await appears(b, "[role=alertdialog]");
    await press(b, "Keep editing", "[role=alertdialog]");
    await goes(b, "[role=alertdialog]");
    assert.equal(await there(b, ".segmented"), true);
    await b.keys(KEY.esc);
    await press(b, "Discard", "[role=alertdialog]");
    await goes(b, "[role=dialog]");
    assert.deepEqual(await calls(b, "save_ai_settings"), []);
  });

  // ---------- nothing is done to the wrong thing, twice, or without asking (issue #12) ----------
  ui("a recipient can be typed", "light", async (b) => {
    await b.load();
    await compose(b);
    await b.type("mara.lind"); // with the keys: after the first letter the cursor went to the text
    assert.deepEqual(await b.js(() => [document.querySelector(".frow input").value, document.querySelector("textarea.body").value]), ["mara.lind", ""]);
  });
  ui("a text with a secret is not sent before asking", "dark", async (b) => {
    await b.load();
    await compose(b, "mara@example.net");
    await fill(b, "textarea.body", "AKIAIOSFODNN7EXAMPLE"); // the example key of the AWS manual
    await ctrl(b, KEY.enter);
    await appears(b, "[role=alertdialog]");
    await b.wait(200);
    assert.deepEqual(await calls(b, "send_message"), []);
    assert.equal(await focused(b), "Cancel");
    await b.keys(KEY.esc);
    await goes(b, "[role=alertdialog]");
    assert.deepEqual(await calls(b, "send_message"), []);
    assert.equal(await there(b, "[role=dialog] .body"), true, "the message is still open");
    await ctrl(b, KEY.enter);
    await press(b, "Continue anyway", "[role=alertdialog]");
    await b.until(() => window.__calls.some(([name]) => name === "send_message"));
  });
  ui("an account is not removed at the first click", "light", async (b) => {
    await b.load();
    await read()(b);
    await settings(b, "Account");
    await press(b, "Remove account", "[role=dialog]");
    await appears(b, "[role=alertdialog]");
    assert.match(await text(b, "[role=alertdialog]"), /alex@example\.com/);
    await press(b, "Cancel", "[role=alertdialog]");
    await goes(b, "[role=alertdialog]");
    assert.deepEqual(await calls(b, "delete_account"), []);
    await press(b, "Remove account", "[role=dialog]");
    await press(b, "Remove account", "[role=alertdialog]");
    await b.until(() => window.__calls.some(([name]) => name === "delete_account"));
    // nothing of it stays on the screen
    await b.keys(KEY.esc);
    await goes(b, "[role=dialog]");
    await b.until(() => !document.body.innerText.includes("alex@example.com"));
  });
  ui("Ctrl+Enter twice sends once", "dark", async (b) => {
    await b.load("slowsend=600");
    await compose(b, "mara@example.net");
    await ctrl(b, KEY.enter);
    await ctrl(b, KEY.enter);
    await goes(b, "[role=dialog]");
    assert.equal((await calls(b, "send_message")).length, 1);
  });
  ui("a message for nobody is not sent, and the cursor goes where the recipient is missing", "light", async (b) => {
    await b.load();
    await compose(b);
    await b.click("textarea.body");
    await b.type("hello");
    await ctrl(b, KEY.enter);
    await b.until(() => /recipient/.test(document.querySelector("[role=alert] .toast, .toast")?.innerText ?? ""));
    assert.equal(await b.js(() => document.activeElement === document.querySelector(".frow input")), true);
    assert.deepEqual(await calls(b, "send_message"), []);
  });
  ui("a message with only a recipient is not lost", "dark", async (b) => {
    await b.load();
    await compose(b, "mara@example.net");
    await b.keys(KEY.esc);
    await appears(b, ".closing");
    await press(b, "Cancel", ".closing");
    assert.equal(await b.js(() => document.querySelector(".frow input").value), "mara@example.net");
  });
  ui("an event being written is not lost", "light", async (b) => {
    await b.load();
    await toCalendar(b);
    await ctrl(b, "n");
    await appears(b, ".title-input");
    await b.settle();
    await b.type("trip");
    await b.keys(KEY.esc);
    await press(b, "Keep editing", "[role=alertdialog]");
    assert.equal(await b.js(() => document.querySelector(".title-input").value), "trip");
    await b.keys(KEY.esc);
    await press(b, "Discard", "[role=alertdialog]");
    await goes(b, ".title-input");
    assert.deepEqual(await calls(b, "calendar_create"), []);
  });
  ui("keys act on the message chosen, even while it loads", "dark", async (b) => {
    await b.load("accounts=1&slow=700");
    await read()(b);
    await b.keys(KEY.down);
    await b.keys("e");
    await b.until(() => window.__calls.some(([name]) => name === "move_message"));
    assert.deepEqual((await calls(b, "move_message")).map((c) => c.uid), [999]);
    await b.load("accounts=1&slow=700");
    await read()(b);
    await b.keys(KEY.down);
    await ctrl(b, "r");
    await appears(b, "[role=dialog] .frow");
    assert.equal(await b.js(() => document.querySelector(".frow input").value), "news@cedarbooks.example");
  });
  ui("a slow message: its header at once, lines in place of the text, then the text at its height", "dark", async (b) => {
    await b.load("accounts=1&slow=700&body=newsletter");
    const subject = await text(b, ".list .item .subject");
    await b.click(".list .item");
    await appears(b, ".reader .lines");
    assert.equal(await text(b, ".reader h1"), subject);
    assert.equal(await there(b, ".reader .card.open .head"), true);
    assert.equal(await there(b, ".reader iframe"), false);
    const before = await b.js(() => document.querySelector(".unfold").offsetHeight);
    // the height goes one way, from the lines to the message
    await b.js(() => {
      const box = document.querySelector(".unfold");
      window.__heights = [];
      const look = () => (window.__heights.push(box.offsetHeight), requestAnimationFrame(look));
      look();
    });
    await b.until(() => document.querySelector(".unfold .content.open"));
    await b.settle();
    const { heights, full, frame } = await b.js(() => ({ heights: window.__heights, full: document.querySelector(".unfold").offsetHeight, frame: document.querySelector(".reader iframe").offsetHeight }));
    assert.ok(full > before && full >= frame, `${before} → ${full}, email ${frame}`);
    assert.ok(heights.every((h, i) => !i || h >= heights[i - 1]), heights.join(" "));
    assert.ok(new Set(heights).size > 3, `it grows a little at a time: ${[...new Set(heights)].join(" ")}`);
    await goes(b, ".reader .lines");
  });
  ui("reduced motion: a message opens without moving", "light", async (b) => {
    await b.load("accounts=1&slow=300&ls.motion=reduced");
    await b.click(".list .item");
    await appears(b, ".reader .lines");
    await b.until(() => document.querySelector(".unfold .content.open"));
    assert.equal(await b.js(() => document.querySelector(".unfold").getAnimations().length), 0);
    await goes(b, ".reader .lines");
  });
  ui("the theme chosen wins over the system's, in the emails too", "dark", async (b) => {
    await b.load("accounts=1");
    await read()(b);
    const look = () => b.js(() => [document.documentElement.dataset.theme, getComputedStyle(document.documentElement).colorScheme, getComputedStyle(document.querySelector(".reader iframe").contentDocument.documentElement).colorScheme]);
    assert.deepEqual(await look(), ["dark", "dark", "dark"]);
    await settings(b, "General");
    await press(b, "Light", "[role=dialog]");
    await b.until(() => {
      const page = document.querySelector(".reader iframe").contentDocument?.documentElement;
      return page && getComputedStyle(page).colorScheme === "light";
    });
    assert.deepEqual(await look(), ["light", "light", "light"]);
    assert.equal(await b.js(() => localStorage.getItem("theme")), "light");
    await press(b, "System", "[role=dialog]");
    assert.equal(await b.js(() => document.documentElement.dataset.theme), "dark");
    assert.equal(await b.js(() => localStorage.getItem("theme")), null);
  });
  ui("comfortable list: two lines, and the place is kept", "light", async (b) => {
    await b.load("n=200");
    const top = () => b.js(() => {
      const s = document.querySelector(".list .scroller").getBoundingClientRect();
      return document.elementFromPoint(s.x + 100, s.y + 5)?.closest(".item")?.dataset.key;
    });
    await b.js(() => (document.querySelector(".list .scroller").scrollTop = 34 * 30 + 4));
    await b.settle();
    const first = await top();
    await settings(b, "Reading and writing");
    await press(b, "Comfortable", "[role=dialog]");
    await b.keys(KEY.esc);
    await goes(b, "[role=dialog]");
    await b.settle();
    assert.equal(await b.js(() => document.querySelector(".list .item").offsetHeight), 54);
    assert.equal(await there(b, ".list .item .preview"), true);
    assert.equal(await top(), first);
  });
  ui("a message is marked as read only by hand, if asked", "dark", async (b) => {
    await b.load("accounts=1&ls.markRead=never");
    await read()(b);
    assert.equal((await calls(b, "get_message"))[0].peek, true);
    assert.equal(await there(b, ".list .item.unread"), true);
    assert.deepEqual(await calls(b, "set_flag"), []);
    await b.load("accounts=1&ls.markRead=delay");
    await read()(b);
    assert.deepEqual(await calls(b, "set_flag"), []);
    await b.until(() => window.__calls.some(([n, a]) => n === "set_flag" && a.flag === "seen" && a.on));
  });
  ui("default reply: Ctrl+R answers everybody, Ctrl+Shift+R one", "light", async (b) => {
    await b.load("accounts=1&ls.reply=all");
    await read()(b);
    assert.equal(await text(b, ".reply-to"), "Reply to everyone");
    assert.match(await b.js(() => document.querySelector(".head [aria-label='Reply All']").title), /\(Ctrl\+R\)/);
    assert.match(await b.js(() => document.querySelector(".head [aria-label=Reply]").title), /\(Ctrl\+Shift\+R\)/);
  });
  ui("undo send: the message waits, comes back whole, and leaves only once", "dark", async (b) => {
    await b.load("ls.undoSend=5");
    await compose(b, "mara@example.net");
    await fill(b, "textarea.body", "hello");
    await ctrl(b, KEY.enter);
    await goes(b, "[role=dialog]");
    await appears(b, ".leaving");
    assert.equal((await calls(b, "hold_message")).length, 1);
    await ctrl(b, "z");
    await appears(b, "[role=dialog] .frow");
    await goes(b, ".leaving");
    assert.deepEqual(await b.js(() => [document.querySelector(".frow input").value, document.querySelector("textarea.body").value]), ["mara@example.net", "hello"]);
    // nothing was changed since, but it is not saved anywhere
    await b.keys(KEY.esc);
    await appears(b, ".closing");
    await press(b, "Cancel", ".closing");
    await ctrl(b, KEY.enter);
    await press(b, "Send now", ".leaving");
    await goes(b, ".leaving");
    await b.wait(300);
    assert.equal((await calls(b, "release_message")).length, 1);
    assert.deepEqual(await calls(b, "send_message"), []);
  });
  ui("undo send: a message that does not leave is still there", "light", async (b) => {
    await b.load("ls.undoSend=5&sendfails=1");
    await compose(b, "mara@example.net");
    await fill(b, "textarea.body", "hello");
    await ctrl(b, KEY.enter);
    await press(b, "Send now", ".leaving");
    await b.until(() => /not sent/.test(document.querySelector(".leaving")?.innerText));
    assert.equal((await calls(b, "save_draft")).length, 1);
    await press(b, "Open it", ".leaving");
    await appears(b, "[role=dialog] .frow");
    assert.equal(await b.js(() => document.querySelector("textarea.body").value), "hello");
  });
  ui("a message that does not load says so, with no other in its place", "light", async (b) => {
    await b.load("accounts=1&failget=999");
    await read()(b);
    await b.keys(KEY.down);
    await b.until(() => /could not be opened/.test(document.querySelector(".reader").innerText));
    const shown = await text(b, ".reader");
    assert.match(shown, /timed out/);
    assert.doesNotMatch(shown, /Mara/);
    await press(b, "Try again", ".reader");
    await b.until(() => window.__calls.filter(([name, args]) => name === "get_message" && args.uid === 999).length === 2);
  });
  ui("events: Enter edits, Del asks, a series offers the choice", "dark", async (b) => {
    await b.load();
    await toCalendar(b, "Dentist");
    await b.keys(KEY.enter);
    await appears(b, ".title-input");
    await b.keys(KEY.esc);
    await goes(b, ".title-input");
    assert.deepEqual(await calls(b, "calendar_update"), []);
    await b.load();
    await toCalendar(b, "Dentist");
    await b.keys(KEY.del);
    await appears(b, "[role=alertdialog]");
    assert.match(await text(b, "[role=alertdialog]"), /Dentist/);
    assert.deepEqual(await calls(b, "calendar_delete"), []);
    await press(b, "Delete", "[role=alertdialog]");
    await b.until(() => window.__calls.some(([name]) => name === "calendar_delete"));
    assert.deepEqual((await calls(b, "calendar_delete")).map((c) => c.href), ["/e4"]);
    await b.load();
    await toCalendar(b, "Stand-up");
    await b.keys(KEY.del);
    await b.until(() => /Only this one[\s\S]*Whole series/.test(document.querySelector(".popover")?.innerText ?? ""));
    assert.deepEqual(await calls(b, "calendar_delete"), []);
  });

  // ---------- keyboard and focus (issue #12) ----------
  for (const [name, open] of [["the composer", (b) => compose(b)], ["the settings", (b) => settings(b)], ["the palette", async (b) => (await ctrl(b, "k"), await appears(b, "[role=dialog]"))], ["the event editor", async (b) => (await ctrl(b, "n"), await appears(b, ".title-input"))]]) {
    ui(`${name}: focus goes in, stays, and comes back`, "dark", async (b) => {
      await b.load("accounts=1");
      await read(3)(b);
      if (name === "the event editor") await toCalendar(b, "Dentist");
      const before = await focused(b);
      await open(b);
      const inside = () => b.js(() => !!document.activeElement.closest("[role=dialog][aria-modal=true]"));
      assert.equal(await inside(), true, "focus inside");
      for (let i = 0; i < 40; i++) {
        await b.keys(KEY.tab);
        assert.equal(await inside(), true, `after ${i + 1} Tab`);
      }
      for (let i = 0; i < 20; i++) {
        await b.keys(KEY.shift, KEY.tab);
        assert.equal(await inside(), true, `after ${i + 1} Shift+Tab`);
      }
      await b.keys(KEY.esc);
      await goes(b, "[role=dialog][aria-modal=true]");
      assert.equal(await focused(b), before, "focus back where it was");
    });
  }
  ui("the list is one stop for Tab, and the arrows move the focus", "light", async (b) => {
    await b.load();
    assert.equal(await b.js(() => [...document.querySelectorAll(".list .item")].filter((e) => e.tabIndex === 0).length), 1);
    await read()(b);
    await b.keys(KEY.down);
    await b.keys(KEY.down);
    assert.equal(await b.js(() => [...document.querySelectorAll(".list .item")].indexOf(document.activeElement)), 2);
    await b.keys(KEY.end);
    assert.equal(await b.js(() => document.activeElement.getAttribute("aria-selected")), "true");
  });
  ui("Page Down goes on down the list, more than once", "light", async (b) => {
    await b.load("accounts=1&n=200");
    await read(1)(b);
    const tops = [];
    for (let page = 0; page < 4; page++) {
      await b.keys(KEY.pageDown);
      await b.wait(400);
      tops.push((await place(b)).top);
    }
    assert.ok(tops.every((y, i) => !i || y > tops[i - 1]), `from the top: ${tops.join(", ")}`);
    // the list still has the keyboard, and Tab goes to a row in view
    assert.equal(await b.js(() => !!document.activeElement.closest(".list .scroller")), true);
    await b.keys(KEY.tab);
    assert.equal(await b.js(() => {
      const [row, list] = [document.activeElement, document.querySelector(".list .scroller")].map((e) => e.getBoundingClientRect());
      return document.activeElement.matches(".list .item[tabindex='0']") && row.top >= list.top - 1 && row.bottom <= list.bottom + 1;
    }), true);
  });
  ui("Space reads on in the open message, from the list", "dark", async (b) => {
    await b.resize(1000, 600);
    await b.load("accounts=1&body=newsletter");
    await read(1)(b);
    await b.settle();
    const top = () => b.js(() => document.querySelector(".reader .scroll").scrollTop);
    await b.keys(" ");
    await b.until(() => document.querySelector(".reader .scroll").scrollTop > 100);
    assert.equal((await calls(b, "get_message")).length, 1);
    await b.wait(400);
    await b.js(() => document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key: " ", shiftKey: true, bubbles: true, cancelable: true })));
    await b.wait(500);
    assert.equal(await top(), 0);
  });
  ui("one-letter shortcuts can be turned off, the others stay", "light", async (b) => {
    await b.load("accounts=1");
    await settings(b, "General");
    await press(b, "Off", "[role=group][aria-label='One-letter shortcuts']");
    await b.keys(KEY.esc);
    await goes(b, ".segmented");
    await read(3)(b);
    for (const key of ["e", "l", "u", "j", "v"]) await b.keys(key);
    await b.wait(100);
    for (const name of ["move_message", "set_flag"]) assert.deepEqual(await calls(b, name), []);
    assert.equal(await there(b, ".palette"), false);
    // and nothing says they work
    assert.equal(await b.js(() => document.querySelector(".reader header button").title), "Archive");
    await ctrl(b, "k");
    await appears(b, ".palette");
    assert.deepEqual(await b.js(() => [...document.querySelectorAll(".palette .keys")].map((e) => e.innerText.replace(/\s+/g, " ").trim()).filter((k) => k.length === 1)), []);
    await b.keys(KEY.esc);
    await goes(b, ".palette");
    await b.keys(KEY.del);
    await b.until(() => window.__calls.some(([name]) => name === "move_message"));
    // remembered
    assert.equal(await b.js(() => localStorage.getItem("letters")), "off");
    await b.load("accounts=1&ls.letters=off");
    await read(3)(b);
    await b.keys("l");
    await b.wait(100);
    assert.deepEqual(await calls(b, "set_flag"), []);
  });
  ui("a menu by keyboard: submenu, back, choice", "dark", async (b) => {
    await b.load("accounts=1&folders=many");
    await b.menu(".list .item:nth-of-type(3)");
    await appears(b, ".ctx");
    for (let i = 0; i < 12 && (await focused(b)) !== "Move to"; i++) await b.keys(KEY.down);
    await b.keys(KEY.right);
    await b.until(() => document.querySelectorAll(".ctx").length === 2);
    await b.keys(KEY.left);
    await b.until(() => document.querySelectorAll(".ctx").length === 1);
    assert.equal(await focused(b), "Move to");
    await b.keys(KEY.enter);
    await b.until(() => document.querySelectorAll(".ctx").length === 2);
    await b.keys(KEY.end);
    assert.equal(await focused(b), "Travel");
    await b.keys(KEY.enter);
    await b.until(() => window.__calls.some(([name]) => name === "move_message"));
    assert.deepEqual((await calls(b, "move_message")).map((c) => [c.uid, c.target]), [[998, "Travel"]]);
  });
  ui("a long submenu scrolls with the wheel", "light", async (b) => {
    await b.load("accounts=1&folders=many");
    await b.menu(".list .item:nth-of-type(3)");
    await appears(b, ".ctx");
    await b.settle();
    const [x, y] = await b.js(() => {
      const r = [...document.querySelectorAll(".ctx .it")].find((e) => e.innerText.trim() === "Move to").getBoundingClientRect();
      return [r.x + r.width / 2, r.y + 10];
    });
    await b.move(x, y);
    await b.until(() => document.querySelectorAll(".ctx").length === 2);
    await b.settle();
    const [sx, sy] = await b.js(() => {
      const r = document.querySelectorAll(".ctx")[1].getBoundingClientRect();
      return [r.x + 40, r.y + 200];
    });
    await b.move(sx, sy);
    await b.wheel(sx, sy, 200);
    await b.until(() => document.querySelectorAll(".ctx")[1]?.scrollTop > 0);
  });
  ui("the palette in the calendar has the commands of the calendar", "light", async (b) => {
    await b.load("accounts=1");
    await read(2)(b);
    await toCalendar(b);
    await ctrl(b, "k");
    await appears(b, ".palette .item");
    const names = await b.js(() => [...document.querySelectorAll(".palette .item")].map((e) => e.innerText.split("\n")[0]));
    assert.ok(names.includes("Month view"));
    assert.deepEqual(names.filter((n) => /^(Reply|Archive|Delete|Flag|Mark as)/.test(n)), []);
  });

  // ---------- words (issue #12) ----------
  for (const [lang, action, folder] of [["en", "Archive", "Archive"], ["it", "Archivia", "Archivio"]]) {
    ui(`the button archives, the folder is the archive: ${lang}`, "light", async (b) => {
      await b.load(`accounts=1&lang=${lang}`);
      await read(3)(b);
      assert.equal((await text(b, ".reader header .tb-btn")).trim(), action);
      assert.equal(await b.js((name) => [...document.querySelectorAll(".sidebar *")].some((e) => !e.children.length && e.textContent.trim() === name), folder), true, "the folder");
      await b.menu(".list .item:nth-of-type(3)");
      await appears(b, ".ctx");
      const names = await b.js(() => [...document.querySelectorAll(".ctx .it")].map((e) => e.innerText.trim().split("\n")[0]));
      assert.ok(names.includes(action), names.join(", "));
      assert.equal(await b.js(() => /\w\|\w/.test(document.body.innerText)), false, "a marker for the translators is shown");
    });
  }

  ui("an account has the same color in the rail and in the settings", "light", async (b) => {
    await b.load();
    await settings(b, "Account");
    const colors = (css) => b.js((s) => [...document.querySelectorAll(s)].map((e) => getComputedStyle(e).backgroundColor), css);
    const marks = await colors(".rail .acct");
    assert.equal(new Set(marks).size, 2);
    assert.deepEqual(await colors(".acc .av:not(.plus)"), marks);
  });

  // ---------- the list: long, and without a connection (issue #12) ----------
  const scroll = (b, to) => b.js((y) => {
    const s = document.querySelector(".list .scroller");
    s.scrollTop = y ?? s.scrollHeight;
  }, to);
  /** where the list is: the message near the top of the view, and how many are loaded */
  const place = (b) => b.js(() => {
    const s = document.querySelector(".list .scroller");
    const { x, y } = s.getBoundingClientRect();
    return { top: Math.round(s.scrollTop), rows: Math.round((s.scrollHeight - 12) / 34), at: document.elementFromPoint(x + 100, y + 60)?.closest(".item")?.dataset.key };
  });
  const more = (b, rows) => b.until((n) => Math.round((document.querySelector(".list .scroller").scrollHeight - 12) / 34) > n, rows);
  const offline = (b, who) => b.js((w) => {
    window.__mock.offline = w;
    window.__calls.length = 0;
  }, who);
  const arrives = (b) => b.js(() => {
    const box = window.__mock.box("acc1", "INBOX");
    box.unshift({ ...box[0], uid: box[0].uid + 1, messageId: `new-${box.length}@mock`, subject: "Just arrived", seen: false, date: Math.floor(Date.now() / 1000) });
    window.__emit("mail://changed", { account: "acc1" });
  });

  for (const [who, load] of [["one account", "accounts=1&n=400"], ["every inbox", "n=400"]]) {
    ui(`a long list keeps its place, with a message open: ${who}`, "light", async (b) => {
      await b.load(load);
      await read(2)(b);
      let before = await place(b);
      for (let page = 0; page < 3; page++) {
        await scroll(b);
        await more(b, before.rows);
        await b.settle();
        const now = await place(b);
        assert.ok(now.top > before.top, `the next page: from ${before.top} to ${now.top}`);
        before = now;
      }
      await scroll(b, 3000);
      await b.settle();
      before = await place(b);
      const changed = async (step) => {
        await b.js(() => (window.__calls.length = 0));
        await step();
        await b.until(() => window.__calls.some(([name]) => name === "list_messages"));
        await b.settle();
        const now = await place(b);
        assert.deepEqual([now.at, now.rows], [before.at, before.rows]);
      };
      await changed(() => arrives(b));
      await changed(() => press(b, "Refresh", ".rail"));
      // who is at the top sees what arrives, and a message chosen comes into view
      await scroll(b, 0);
      await b.settle();
      await arrives(b);
      await b.until(() => document.querySelectorAll(".list .item")[1]?.innerText.includes("Just arrived"));
      await scroll(b, 3000);
      await b.settle();
      await b.keys(KEY.down);
      await b.until(() => document.querySelector(".list .scroller").scrollTop < 200);
    });
  }
  ui("no message is skipped further down after some are archived", "dark", async (b) => {
    await b.load("n=100");
    await read(1)(b);
    for (let done = 1; done <= 4; done++) {
      await b.keys("e");
      await b.until((n) => window.__calls.filter(([name]) => name === "move_message").length === n, done);
      await b.settle();
    }
    for (let page = 0; page < 6; page++) {
      await scroll(b);
      await b.wait(150);
    }
    assert.equal((await place(b)).rows, 196);
  });
  ui("mail that arrives while the next page is loading is not missed", "light", async (b) => {
    await b.load("accounts=1&n=200");
    await b.js(() => {
      const { invoke } = window.__TAURI_INTERNALS__;
      window.__TAURI_INTERNALS__.invoke = async (name, args) => {
        if (name === "list_messages" && args.offset) {
          window.__asked = true;
          await new Promise((ok) => setTimeout(ok, 1500));
        }
        return invoke(name, args);
      };
    });
    await scroll(b);
    await b.until(() => window.__asked);
    await arrives(b);
    await more(b, 100);
    await scroll(b, 0);
    await b.until(() => document.querySelector(".list .item")?.innerText.includes("Just arrived"));
  });
  ui("a search counts its results when it has them, also in words", "light", async (b) => {
    await b.load();
    await ctrl(b, "f");
    await b.type("mara");
    assert.match(await text(b, ".list .titles"), /90 messages/);
    await b.until(() => /^\d+ results$/.test(document.querySelector(".list [role=status]").textContent));
    assert.match(await text(b, ".list .titles"), /\n+\d+ results$/);
  });
  ui("without a connection the saved mail stays, and the list says it is not up to date", "dark", async (b) => {
    await b.load("offline=all");
    await appears(b, ".list .stale");
    assert.match(await text(b, ".list .stale"), /Alex Doe, Studio/);
    assert.match(await b.js(() => document.querySelector(".list [role=status]").textContent), /Not up to date: Alex Doe, Studio/);
    assert.match(await text(b, ".list .titles"), /90 messages/);
    assert.match(await text(b, ".toast"), /alex@example\.com: .*\nalex@studio\.example: /);
    // it goes on with the older ones, as far as they are saved
    for (const rows of [80, 89]) {
      await scroll(b);
      await more(b, rows - 1);
    }
    assert.equal((await place(b)).rows, 90);
    await offline(b, "");
    await press(b, "Try again", ".list");
    await goes(b, ".list .stale");
  });
  ui("of two accounts, the one that does not answer keeps its mail in the list", "light", async (b) => {
    await b.load("offline=acc2");
    await appears(b, ".list .stale");
    assert.doesNotMatch(await text(b, ".list .stale"), /Alex/);
    assert.deepEqual(await b.js(() => [...new Set([...document.querySelectorAll(".list .item .acct")].map((e) => e.title))].sort()), ["Alex Doe", "Studio"]);
  });
  ui("at the end of the list, a server that does not answer is not asked without end", "dark", async (b) => {
    await b.load("n=400");
    await offline(b, "all");
    await b.js(() => {
      const { invoke } = window.__TAURI_INTERNALS__;
      window.__TAURI_INTERNALS__.invoke = (name, args) => (name === "cached_messages" ? Promise.resolve(null) : invoke(name, args));
    });
    await scroll(b);
    await appears(b, ".toast");
    await b.wait(900);
    const asked = (await calls(b, "list_messages")).length;
    assert.ok(asked <= 4, `${asked} requests in a second`);
  });
  ui("a list that does not load says why, and tries again", "light", async (b) => {
    await b.load("offline=all&nocache=all");
    assert.match(await text(b, ".list [role=alert]"), /could not be loaded\n+alex@example\.com: Could not resolve/);
    assert.doesNotMatch(await text(b, ".list"), /caught up|0 messages/);
    assert.equal((await text(b, ".sidebar")).match(/Folders not loaded/g).length, 2);
    await offline(b, "");
    await press(b, "Try again", ".list");
    await b.until(() => document.querySelectorAll(".list .item").length > 3);
    assert.equal(await there(b, ".list [role=alert]"), false);
  });
  ui("at the first start the mail is on its way, not absent", "dark", async (b) => {
    await b.go(`${desk.url}?nocache=all&latency=700`);
    await appears(b, ".list .spinner");
    assert.doesNotMatch(await text(b, ".list"), /caught up|0 messages/);
    await b.until(() => document.querySelectorAll(".list .item").length > 3);
  });
  ui("a folder never opened does not show the mail of the one before", "light", async (b) => {
    await b.load("accounts=1&unsaved=Travel&latency=700");
    await press(b, "Travel", ".sidebar");
    await appears(b, ".list .spinner");
    assert.deepEqual([await text(b, ".list h1"), await b.js(() => document.querySelectorAll(".list .item").length)], ["Travel", 0]);
    await b.until(() => document.querySelectorAll(".list .item").length === 6);
  });

  // ---------- room (issue #12) ----------
  ui("in a narrow list the count gives way before the name of the mailbox", "dark", async (b) => {
    await b.resize(940, 560);
    await b.load("lang=it");
    await b.click(".list .item");
    await b.settle();
    const cut = await b.js(() => ["h1", "p"].map((e) => document.querySelector(`.list .titles ${e}`)).map((e) => e.scrollWidth > e.clientWidth));
    assert.deepEqual(cut, [false, true]);
  });
  ui("the message has room at every width, also with the assistant", "dark", async (b) => {
    for (const width of [940, 1040, 1041, 1100, 1199, 1200, 1279, 1280, 1320, 1440, 1519, 1520, 1659, 1660, 1900]) {
      await b.resize(width, 840);
      await b.load("accounts=1&lang=it");
      await read()(b);
      await b.settle();
      const look = () => b.js(() => {
        const header = document.querySelector(".reader header");
        return { reader: Math.round(document.querySelector(".island.reader").getBoundingClientRect().width), toolbarCut: header.scrollWidth - header.clientWidth, past: document.querySelector(".window").scrollWidth - innerWidth };
      });
      for (const [when, least] of [["without the assistant", 370], ["with the assistant", 480]]) {
        const { reader, toolbarCut, past } = await look();
        assert.ok(reader >= least, `${width} ${when}: the reader has ${reader}`);
        assert.ok(toolbarCut <= 0 && past <= 0, `${width} ${when}: toolbar cut by ${toolbarCut}, window by ${past}`);
        if (when.startsWith("without")) {
          await ctrl(b, "j");
          await appears(b, ".panel");
          await b.settle();
        }
      }
    }
  });
  ui("an error does not cover the buttons of the window in front", "dark", async (b) => {
    const event = async () => {
      await toCalendar(b, "Dentist");
      await b.keys(KEY.enter);
      await appears(b, ".title-input");
    };
    for (const [width, height, open] of [[1320, 840, () => settings(b, "Assistant")], [940, 560, () => settings(b, "Account")], [940, 560, event]]) {
      await b.resize(width, height);
      await b.load();
      // a refresh that fails when the window is already open
      await b.js(() => {
        const { invoke } = window.__TAURI_INTERNALS__;
        const failed = new Promise((_, no) => (window.__fail = () => no("Could not resolve imap.example.com: failed to lookup address information: Temporary failure in name resolution")));
        window.__TAURI_INTERNALS__.invoke = (name, args) => (name === "list_folders" ? failed : invoke(name, args));
      });
      await press(b, "Refresh", ".rail");
      await open();
      await b.js(() => window.__fail());
      await appears(b, ".toast");
      await b.settle();
      const covered = await b.js(() => {
        const t = document.querySelector(".toast").getBoundingClientRect();
        const over = (r) => r.right > t.left && r.left < t.right && r.bottom > t.top && r.top < t.bottom;
        return [...document.querySelectorAll("[role=dialog] footer button")].filter((e) => over(e.getBoundingClientRect())).map((e) => e.innerText.trim());
      });
      assert.deepEqual(covered, [], `${width}×${height}`);
      assert.equal(await b.js(() => document.querySelector("[role=dialog] footer").querySelectorAll("button").length > 0), true);
    }
  });
  ui("a notice does not cover the palette", "light", async (b) => {
    await b.resize(940, 560);
    await b.load("offline=all");
    await read()(b);
    await ctrl(b, "k");
    await appears(b, ".palette .item");
    // behind the window the mouse does not get there: a refresh that was under way
    await b.js(() => [...document.querySelectorAll(".rail button")].find((e) => e.getAttribute("aria-label") === "Refresh").click());
    await appears(b, ".toast");
    await b.settle();
    const [end, start] = await b.js(() => [document.querySelector(".palette").getBoundingClientRect().bottom, document.querySelector(".toast").getBoundingClientRect().top]);
    assert.ok(end <= start, `the palette ends at ${end}, the notice starts at ${start}`);
    await b.keys(KEY.up);
    await b.settle();
    assert.ok(await b.js(() => {
      const r = document.querySelector(".palette .item.on").getBoundingClientRect();
      return document.elementFromPoint(r.x + 40, r.y + r.height / 2)?.closest(".item.on");
    }), "the last entry can be reached");
    assert.equal(await b.js(() => document.querySelector(".palette .item.on") === [...document.querySelectorAll(".palette .item")].at(-1)), true, "a mouse that is still does not take the choice");
  });

  // ---------- undo ----------
  const subjects = (b) => b.js(() => window.__mock.box("acc1", "INBOX").map((m) => m.messageId));
  for (const [how, undo] of [["the button", (b) => b.click(".toast .undo")], ["Ctrl+Z", (b) => ctrl(b, "z")]]) {
    ui(`an archived message comes back, and opens again: ${how}`, "dark", async (b) => {
      await b.load("accounts=1");
      const before = await subjects(b);
      await read(3)(b);
      const title = await text(b, ".reader h1, .reader h2");
      await b.keys("e");
      await appears(b, ".toast .undo");
      assert.equal((await subjects(b)).length, before.length - 1);
      await b.settle();
      await undo(b);
      await b.until(() => /1 message put back/.test(document.querySelector(".toast")?.innerText ?? ""));
      assert.deepEqual(await subjects(b), before);
      assert.deepEqual(await calls(b, "undo_move"), [{ account: "acc1", folder: "INBOX", target: "Archive", ids: ["acc1-INBOX-2@mock"] }]);
      await b.until((s) => document.querySelector(".reader h1, .reader h2")?.innerText === s, title);
      assert.equal(await b.js(() => [...document.querySelectorAll(".list .item")].findIndex((e) => e.getAttribute("aria-selected") === "true")), 2, "in its place");
    });
  }
  ui("several deleted messages, of two accounts, come back", "light", async (b) => {
    await b.load();
    const count = () => b.js(() => ["acc1", "acc2"].map((a) => window.__mock.box(a, "INBOX").length));
    const before = await count();
    await b.click(".list .item:nth-of-type(1)");
    await b.click(".list .item:nth-of-type(5)", { holding: KEY.shift });
    await b.keys(KEY.del);
    await appears(b, ".toast .undo");
    assert.equal((await count()).reduce((x, y) => x + y), before.reduce((x, y) => x + y) - 5);
    await ctrl(b, "z");
    await b.until(() => /5 messages put back/.test(document.querySelector(".toast")?.innerText ?? ""));
    assert.deepEqual(await count(), before);
  });
  ui("“Undo” says when a message is no longer there, and is not offered without a way to find it", "dark", async (b) => {
    await b.load("accounts=1");
    await read(2)(b);
    await b.keys("e");
    await appears(b, ".toast .undo");
    await b.js(() => void (window.__mock.boxes["acc1\0Archive"] = []));
    await ctrl(b, "z");
    await b.until(() => /1 message was no longer there/.test(document.querySelector(".toast.error")?.innerText ?? ""));
    await b.load("accounts=1");
    await b.js(() => window.__mock.box("acc1", "INBOX").forEach((m) => (m.messageId = null)));
    await press(b, "Refresh", ".rail");
    await b.until(() => window.__calls.filter(([n]) => n === "list_messages").length > 1);
    await b.settle();
    await read(2)(b);
    await b.keys("e");
    await b.until(() => /Archived/.test(document.querySelector(".toast")?.innerText ?? ""));
    assert.equal(await there(b, ".toast .undo"), false);
  });
  // ---------- zoom ----------
  ui("motion: smooth or reduced, applied at once and remembered", "dark", async (b) => {
    const now = () => b.js(() => document.documentElement.dataset.motion);
    const pressed = () => b.js(() => [...document.querySelectorAll('[aria-label="Motion"] button')].map((e) => [e.innerText, e.getAttribute("aria-pressed")]));
    // how long the entrance of a window and the answer of a button last, in ms
    const times = () => b.js(() => [getComputedStyle(document.querySelector(".sheet")).animationDuration, getComputedStyle(document.querySelector(".tb-btn")).transitionDuration.split(",")[0]].map((s) => parseFloat(s) * 1000));
    await b.load();
    assert.equal(await now(), "smooth");
    await settings(b, "General");
    assert.deepEqual(await pressed(), [["Smooth", "true"], ["Reduced", "false"]]);
    assert.deepEqual(await times(), [200, 160]); // the color a button had fades; the new one is there at once
    await press(b, "Reduced");
    assert.equal(await now(), "reduced");
    assert.deepEqual(await pressed(), [["Smooth", "false"], ["Reduced", "true"]]);
    assert.ok((await times()).every((ms) => ms < 1));
    // the choice is still there after a restart, and everything opens and closes as before
    await b.load("reset=0");
    assert.equal(await now(), "reduced");
    await ctrl(b, "k");
    await appears(b, ".palette");
    await b.keys(KEY.esc);
    await goes(b, ".palette");
    await settings(b, "General");
    await press(b, "Smooth");
    assert.equal(await now(), "smooth");
    assert.equal(await b.js(() => localStorage.getItem("motion")), null, "the system's own choice is not an exception");
  });

  ui("“macOS style” of earlier versions is now smooth", "light", async (b) => {
    await b.load("ls.motion=full");
    assert.equal(await b.js(() => document.documentElement.dataset.motion), "smooth");
  });

  ui("nothing blurred is drawn around a message as tall as its email", "dark", async (b) => {
    await b.load("body=long");
    await b.click(".list .item");
    const { height, shadow } = await b.until(() => {
      const card = document.querySelector(".card.open");
      return card?.offsetHeight > 10000 && { height: card.offsetHeight, shadow: getComputedStyle(card).boxShadow };
    });
    // each shadow is "color x y blur spread": without the GPU the blur would be drawn again at every frame
    const blurs = [...shadow.matchAll(/(-?[\d.]+)px (-?[\d.]+)px ([\d.]+)px (-?[\d.]+)px/g)].map((m) => Number(m[3]));
    assert.ok(blurs.length > 0 && blurs.every((n) => n === 0), `${height} px, ${shadow}`);
  });

  ui("Ctrl with +, - and 0: larger, smaller, as before, and it is remembered", "dark", async (b) => {
    const zoom = (z) => b.until((v) => window.__mock.zoom === v, z);
    await b.resize(1320, 840);
    await b.load();
    for (const [key, to] of [["+", 1.1], ["=", 1.25], ["-", 1.1], ["0", 1], ["-", 0.9]]) {
      await ctrl(b, key);
      await zoom(to);
    }
    assert.match(await text(b, ".toast"), /90%/);
    await b.load("reset=0");
    await zoom(0.9);
    // also with a window open, and from the settings
    await settings(b, "General");
    await ctrl(b, "0");
    await zoom(1);
    await press(b, "Larger", ".sheet, [role=dialog]");
    await zoom(1.1);
  });
  ui("the zoom stops where the window has no more room, and comes back with it", "light", async (b) => {
    const zoom = (z) => b.until((v) => window.__mock.zoom === v, z);
    await b.load("ls.zoom=2");
    await b.until(() => window.__mock.zoom > 1.3 && window.__mock.zoom < 1.45);
    await ctrl(b, "+");
    await b.until(() => /no room for more/.test(document.querySelector(".toast")?.innerText ?? ""));
    await b.resize(940, 560);
    await zoom(1);
    await b.resize(1320, 840);
    await b.until(() => window.__mock.zoom > 1.3);
  });
  ui("the all-day events that are over look over, those still running do not", "light", async (b) => {
    await b.load();
    await b.keys(KEY.ctrl, "2");
    await appears(b, ".hours");
    // last week, so that the day of the run does not matter
    await b.js(() => {
      const events = window.__mock.events();
      const sample = events.find((e) => e.allDay && e.title === "Sunny all day");
      const midnight = (days) => new Date(new Date().setHours(0, 0, 0, 0)).setDate(new Date().getDate() + days);
      for (const [title, from, to] of [["Over", -7, -6], ["Running", -7, 2]]) {
        events.push({ ...sample, id: title, uid: title, href: "/" + title, title, start: midnight(from), end: midnight(to), occurrence: midnight(from) });
      }
    });
    await press(b, "Refresh", ".rail");
    await b.keys(KEY.left);
    const past = (title) => b.until((t) => {
      const e = [...document.querySelectorAll(".chip.allday")].find((x) => x.innerText.trim() === t);
      return e && [e.classList.contains("past")];
    }, title);
    assert.deepEqual(await past("Over"), [true]);
    assert.deepEqual(await past("Running"), [false]);
  });
  ui("the window of an event stays inside the app, also when it grows", "light", async (b) => {
    const inside = () => b.js(() => {
      const { top, bottom, left, right } = document.querySelector(".popover").getBoundingClientRect();
      return top >= 0 && left >= 0 && bottom <= innerHeight && right <= innerWidth;
    });
    await b.resize(940, 560);
    await b.load();
    await toCalendar(b, "Stand-up");
    assert.ok(await inside());
    await b.click(".popover .btn.danger");
    await b.until(() => /Whole series/.test(document.querySelector(".popover")?.innerText ?? ""));
    await b.settle();
    assert.ok(await inside(), "with the question about the series");
    await b.load();
    await toCalendar(b, "Poster");
    const before = await b.js(() => document.querySelector(".popover").offsetHeight);
    await b.click(".popover .tally");
    await b.until((h) => document.querySelector(".popover").offsetHeight > h, before);
    await b.settle();
    assert.ok(await inside(), "with the guests");
    await b.resize(940, 480);
    await b.settle();
    assert.ok(await inside(), "in a window that shrinks");
  });
  ui("a new version waits behind the windows, and in the settings is within reach", "dark", async (b) => {
    await b.load("update=1");
    await settings(b, "General");
    await press(b, "Check for updates", "[role=dialog]");
    await appears(b, ".found");
    assert.equal(await there(b, ".update"), false);
    await b.keys(KEY.tab);
    assert.equal(await focused(b), "Update and restart");
    await b.keys(KEY.esc);
    await appears(b, ".update");
    await compose(b);
    assert.equal(await there(b, ".update"), false);
    await b.keys(KEY.esc);
    await appears(b, ".update");
    await ctrl(b, "2");
    await ctrl(b, "n");
    await appears(b, ".title-input");
    assert.equal(await there(b, ".update"), false);
  });
  ui("a day of the month shows its events whole, or says how many more", "light", async (b) => {
    for (const height of [560, 700, 840]) {
      await b.resize(1100, height);
      await b.load("ls.mode=calendar&ls.cal.view=%22month%22");
      await b.until(() => document.querySelectorAll(".cell .chip").length);
      await b.settle();
      assert.deepEqual(await b.js(() => [...document.querySelectorAll(".cell")].filter((c) => c.scrollHeight > c.clientHeight + 1).map((c) => c.innerText)), [], `${height} px`);
    }
  });

  // ---------- asked from outside: the tray and the notifications ----------
  const shown = (b, target) => b.js((t) => window.__emit("app://show", t), target);
  ui("the tray opens the window where it says", "dark", async (b) => {
    await b.load("accounts=2&show=calendar");
    await b.until(() => document.querySelectorAll(".block").length > 2);
    await shown(b, "inbox");
    await b.until(() => document.querySelectorAll(".block").length === 0 && document.querySelector("[role=option]")?.checkVisibility());
    await shown(b, "settings");
    await appears(b, "[role=dialog]");
    await b.keys(KEY.esc);
    await goes(b, "[role=dialog]");
    await shown(b, "compose");
    await appears(b, "[role=dialog] .frow");
  });
  ui("a message being written stays when the tray asks for something else", "light", async (b) => {
    await b.load("accounts=1");
    await compose(b, "mara@example.test");
    for (const t of ["settings", "calendar", "compose", "nonsense:1"]) await shown(b, t);
    await b.settle();
    assert.equal(await b.js(() => document.querySelectorAll("[role=dialog]").length), 1);
    // quitting from the tray asks first, and stops the daemon only on a yes
    await b.js(() => window.__emit("app://quit", null));
    await b.until(() => document.body.innerText.includes("Quit Yatagarasu?"));
    assert.deepEqual(await calls(b, "quit"), []);
    await press(b, "Quit");
    await b.until(() => window.__calls.some(([n]) => n === "quit"));
    assert.deepEqual(await calls(b, "quit"), [{ daemon: true }]);
  });
  ui("a clicked notification opens its message at once, also when the servers do not answer", "dark", async (b) => {
    for (const [accounts, more] of [[1, ""], [2, ""], [2, "&nocache=acc1"]]) {
      await b.load(`accounts=${accounts}&show=mail:acc1:998&latency=60000${more}`);
      await b.until(() => {
        const wanted = window.__mock.box("acc1", "INBOX").find((m) => m.uid === 998).subject;
        return document.querySelector(".reader h1.subject")?.innerText === wanted;
      });
      assert.deepEqual((await calls(b, "get_message")).map((a) => [a.account, a.uid]), [["acc1", 998]]);
    }
  });
  ui("a message clicked while a window is open waits for it, and then opens", "light", async (b) => {
    await b.load("accounts=2");
    const got = () => b.js(() => window.__calls.some(([n, a]) => n === "get_message" && a.uid === 997));
    await settings(b, "General");
    await shown(b, "mail:acc2:997");
    await b.settle();
    assert.equal(await got(), false);
    await b.keys(KEY.esc);
    await b.until(() => window.__calls.some(([n, a]) => n === "get_message" && a.uid === 997 && a.account === "acc2"));
  });
  ui("Ctrl+Q closes the window and leaves the background mail; F5 checks", "dark", async (b) => {
    await b.load("accounts=1");
    const before = await b.js(() => window.__calls.length);
    await b.keys(KEY.f5);
    await b.until((n) => window.__calls.length > n, before);
    await ctrl(b, "q");
    await b.until(() => window.__calls.some(([n]) => n === "quit"));
    assert.deepEqual(await calls(b, "quit"), [{ daemon: false }]);
  });
  ui("the settings say what the daemon is doing", "light", async (b) => {
    const says = (words) => b.until((w) => document.querySelector("[role=dialog]")?.innerText.includes(w), words);
    await b.load("accounts=1&daemon=paused");
    await settings(b, "General");
    await says("Paused");
    await press(b, "Resume");
    await says("system tray");
    assert.deepEqual(await calls(b, "daemon_set_paused"), [{ paused: false }]);
    await b.load("accounts=1&daemon=error&tray=0");
    await settings(b, "General");
    await says("Not connected: Studio");
    await says("AppIndicator and KStatusNotifierItem Support");
  });
});

// The focus ring is drawn only in the window that has the keyboard: these run with that one alone.
describe("the interface, with the keyboard", { skip }, () => {
  before(async () => {
    const b = await desk.alone("dark");
    await b.load("accounts=1");
    await b.until(() => document.hasFocus());
  });
  ui("Super and Alt are not for the app, alone or with a letter", "dark", async (b) => {
    await b.load("accounts=1");
    await read(3)(b);
    await b.settle();
    await b.js(() => (window.__calls.length = 0));
    const before = decode(await b.shot());
    for (const key of [KEY.alt, KEY.meta]) await b.keys(key);
    // as WebKitGTK reports a real Super+E: an ordinary key, then a plain "e"
    await b.js(() => {
      const send = (type, key) => document.activeElement.dispatchEvent(new KeyboardEvent(type, { key, bubbles: true, cancelable: true }));
      send("keydown", "Super");
      for (const key of ["e", "Delete", "l", "u"]) (send("keydown", key), send("keyup", key));
      send("keyup", "Super");
    });
    for (const key of ["e", "l", "u", KEY.del]) await b.keys(KEY.alt, key);
    await b.settle();
    assert.deepEqual((await b.js(() => window.__calls)).map(([name]) => name), []);
    const now = decode(await b.shot());
    let changed = 0;
    for (let y = 0; y < now.height; y += 2) for (let x = 0; x < now.width; x += 2) if (now.at(x, y).some((v, i) => Math.abs(v - before.at(x, y)[i]) > 8)) changed++;
    assert.equal(changed, 0, "nothing on the screen changed");
  });
  ui("Tab reaches a notice from the window in front, and the focus goes back there", "dark", async (b) => {
    await b.load("accounts=1");
    await read(2)(b);
    await b.keys("e");
    await appears(b, ".toast .undo");
    await ctrl(b, "k");
    await appears(b, ".palette .item");
    const at = () => b.js(() => document.activeElement.getAttribute("aria-label") || document.activeElement.innerText);
    const seen = [];
    for (let i = 0; i < 4; i++) {
      await b.keys(KEY.tab);
      seen.push(await at());
    }
    assert.deepEqual(seen, ["Close", "Undo", "Close", "Type a command, folder, or person"]);
    await b.keys(KEY.shift, KEY.tab);
    assert.ok(await b.js(() => !!document.activeElement.closest(".toast")), "backwards too");
    await b.keys(KEY.enter);
    await goes(b, ".toast");
    await b.until(() => document.activeElement.closest(".palette"));
  });
  /** the quick sign-in of alex@gmail.com, with the browser open */
  const signingIn = async (b, query = "accounts=0") => {
    await b.load(`${query}&oauth=1`);
    if (query !== "accounts=0") {
      await settings(b);
      await press(b, "Add account");
    }
    await fill(b, "#f-email", "alex@gmail.com");
    await press(b, "Sign in with Google");
    await b.until(() => window.__mock.authorize);
  };
  const authorize = (b) => b.js(() => void window.__mock.authorize());
  /** Puts a letter before the address, with the mouse and the keyboard: a field that is off does not take it. */
  const retype = async (b, css = "#f-email") => {
    await b.click(css);
    await b.keys(KEY.home);
    await b.keys("b");
  };
  const savedAs = async (b) => {
    await b.until(() => window.__calls.some(([name]) => name === "save_account"));
    const [{ input: { account } }, ...more] = await calls(b, "save_account");
    assert.equal(more.length, 0, "saved once");
    return [account.email, account.username, account.auth, account.oauth?.provider, account.imapHost, account.smtpHost];
  };
  const GMAIL = ["alex@gmail.com", "alex@gmail.com", "oauth2", "google", "imap.gmail.com", "smtp.gmail.com"];
  ui("an address typed while the browser is open is not saved with the access of another", "dark", async (b) => {
    await signingIn(b);
    await retype(b);
    await authorize(b);
    assert.deepEqual(await savedAs(b), GMAIL);
  });
  ui("a mail service chosen while the browser is open does not get the access of another", "dark", async (b) => {
    await signingIn(b);
    assert.equal(await text(b, ".presets .chip:nth-child(3)"), "iCloud");
    await b.click(".presets .chip:nth-child(3)");
    await authorize(b);
    assert.deepEqual(await savedAs(b), GMAIL);
  });
  ui("the app password cannot be chosen while the browser is open", "dark", async (b) => {
    await signingIn(b);
    assert.equal(await text(b, ".alt .link"), "Use an app password");
    await b.click(".alt .link");
    await authorize(b);
    assert.deepEqual(await savedAs(b), GMAIL);
  });
  ui("a cancelled sign-in saves nothing and gives the form back", "dark", async (b) => {
    await signingIn(b);
    await press(b, "Cancel");
    await b.until(() => /Sign-in cancelled/.test(document.querySelector("[role=dialog] [role=alert]")?.innerText));
    assert.equal((await calls(b, "save_account")).length, 0);
    await retype(b);
    assert.equal(await b.js(() => document.querySelector("#f-email").value), "balex@gmail.com");
    await b.js(() => void (window.__mock.authorize = null));
    await press(b, "Sign in with Google");
    await b.until(() => window.__mock.authorize);
    await authorize(b);
    assert.equal((await savedAs(b))[0], "balex@gmail.com");
  });
  /** where the window and what is in it are, once still */
  const layout = async (b) => {
    await b.settle();
    return b.js(() => {
      const box = (css, of) => {
        const { top, left, width, height } = of.getBoundingClientRect();
        return { css, top, left, width, height };
      };
      const label = document.createRange();
      label.selectNodeContents([...document.querySelector(".quick .btn.primary").childNodes].findLast((n) => n.nodeType === 3 && n.textContent.trim()));
      return [...["[role=dialog]", "#f-email", ".quick .btn.primary", ".alt"].map((css) => box(css, document.querySelector(css))), box("its label", label)];
    });
  };
  for (const [address, service] of [["alex@gmail.com", "Google"], ["alex@outlook.com", "Microsoft"]])
    for (const [where, accounts] of [["first run", 0], ["Add account", 1]])
      ui(`the ${service} sign-in from ${where} keeps the window and what is in it where they are`, "dark", async (b) => {
        await b.load(`accounts=${accounts}&oauth=1`);
        if (accounts) {
          await settings(b);
          await press(b, "Add account");
        }
        await fill(b, "#f-email", address);
        await appears(b, ".quick .btn.primary");
        const idle = await layout(b);
        const signIn = async () => {
          await b.js(() => void (window.__mock.authorize = null));
          await press(b, `Sign in with ${service}`);
          await b.until(() => window.__mock.authorize);
        };
        await signIn();
        assert.deepEqual(await layout(b), idle, "waiting");
        assert.equal((await text(b, "[role=dialog]")).split("Complete the sign-in in the browser…").length, 2, "said once");
        assert.equal(await text(b, "[role=dialog] [role=status]"), "Complete the sign-in in the browser…");
        await press(b, "Cancel");
        await b.until(() => /Sign-in cancelled/.test(document.querySelector("[role=dialog] [role=alert]")?.innerText));
        assert.deepEqual(await layout(b), idle, "cancelled");
        // the account is still being saved
        await b.js(() => {
          const { invoke } = window.__TAURI_INTERNALS__;
          window.__TAURI_INTERNALS__.invoke = (name, args) => (name === "save_account" ? new Promise(() => {}) : invoke(name, args));
        });
        await signIn();
        await authorize(b);
        await b.until(() => /Access authorized\./.test(document.querySelector("[role=dialog] [role=status]")?.innerText));
        assert.deepEqual(await layout(b), idle, "authorized and saving");
      });
  ui("a long sign-in error is shown whole", "dark", async (b) => {
    await signingIn(b);
    const reason = "The server refused the authorization. ".repeat(12).trim();
    await b.js((r) => window.__mock.refuse(r), reason);
    await appears(b, "[role=dialog] [role=alert]");
    await b.settle();
    assert.equal(await text(b, "[role=dialog] [role=alert]"), reason);
    assert.ok(await b.js(() => {
      const e = document.querySelector("[role=dialog] [role=alert]");
      return e.scrollHeight <= e.clientHeight && e.scrollWidth <= e.clientWidth && e.getBoundingClientRect().bottom <= document.querySelector(".alt").getBoundingClientRect().top - 4;
    }), "nothing cut or covered");
  });
  ui("a sign-in left for another account saves neither, also if it was authorized just then", "dark", async (b) => {
    await signingIn(b, "accounts=1");
    await b.js(() => void (window.__mock.refuse = null)); // the cancel comes too late
    await b.click(".acc-list .acc");
    await press(b, "Discard");
    await b.until(() => document.querySelector(".acc-list .acc").getAttribute("aria-current") === "true");
    await authorize(b);
    await b.settle();
    assert.equal((await calls(b, "save_account")).length, 0);
    assert.equal(await there(b, "[role=dialog] .status"), false, "and says nothing on the other account");
    assert.deepEqual((await calls(b, "oauth_discard")).map((c) => c.signIn), [1], "the late access is thrown away");
  });
  ui("a sign-in left by closing the window saves nothing, also if it was authorized just then", "dark", async (b) => {
    await signingIn(b, "accounts=1");
    await b.js(() => void (window.__mock.refuse = null)); // the cancel comes too late
    await press(b, "Close", "[role=dialog]");
    await press(b, "Discard");
    await goes(b, "#f-email");
    assert.equal((await calls(b, "oauth_cancel")).length, 1);
    await authorize(b);
    await b.settle();
    assert.equal((await calls(b, "save_account")).length, 0);
    assert.deepEqual((await calls(b, "oauth_discard")).map((c) => c.signIn), [1], "the late access is thrown away");
  });
  ui("an account already there is authorized and saved with its own address", "dark", async (b) => {
    await b.load("accounts=1&oauth=1");
    await settings(b);
    const before = await b.js(() => window.__mock.accounts[0].email);
    await press(b, "OAuth2");
    await press(b, "Sign in with the browser");
    await b.until(() => window.__mock.authorize);
    await authorize(b);
    await b.until(() => /Press “Save” to store it/.test(document.querySelector("[role=dialog]").innerText));
    await press(b, "Save", "[role=dialog] footer");
    const [email, , auth] = await savedAs(b);
    assert.deepEqual([email, auth], [before, "oauth2"]);
  });
  /** the same from the full form, for an address of no known service */
  const signingInByHand = async (b) => {
    await b.load("accounts=0");
    await fill(b, "#f-email", "alex@studio.example");
    await appears(b, "#f-user");
    await press(b, "OAuth2");
    await fill(b, "#f-cid", "client");
    await press(b, "Sign in with the browser");
    await b.until(() => window.__mock.authorize);
  };
  const authorized = async (b) => {
    await authorize(b);
    await b.until(() => /Access authorized/.test(document.querySelector("[role=dialog]").innerText));
  };
  ui("a sign-in from the full form leaves the account to add, as it was authorized", "dark", async (b) => {
    await signingInByHand(b);
    for (const css of ["#f-email", "#f-user", "#f-cid"]) await retype(b, css);
    await b.click(".presets .chip:nth-child(3)");
    await authorized(b);
    assert.match(await text(b, "[role=dialog]"), /Access authorized\. Press “Add” to store it\./);
    assert.equal((await calls(b, "save_account")).length, 0);
    await fill(b, "#f-imap", "imap.studio.example"); // the servers come after the sign-in in the form
    await fill(b, "#f-smtp", "smtp.studio.example");
    await press(b, "Add", "[role=dialog] footer");
    assert.deepEqual(await savedAs(b), ["alex@studio.example", "alex@studio.example", "oauth2", "google", "imap.studio.example", "smtp.studio.example"]);
  });
  ui("an account changed after the sign-in must be authorized again", "dark", async (b) => {
    await signingInByHand(b);
    await authorized(b);
    await fill(b, "#f-imap", "imap.studio.example");
    await fill(b, "#f-smtp", "smtp.studio.example");
    await retype(b);
    await press(b, "Add", "[role=dialog] footer");
    await b.until(() => /Sign in again/.test(document.querySelector("[role=dialog] [role=alert]")?.innerText));
    assert.equal((await calls(b, "save_account")).length, 0);
    // “Verify” does not send the access to it either
    await press(b, "Verify", "[role=dialog] footer");
    await b.settle();
    assert.equal((await calls(b, "test_account")).length, 0);
    // a second sign-in that is cancelled leaves the first access behind: still not for this address
    await press(b, "Sign in again");
    await press(b, "Cancel sign-in");
    await b.until(() => /Sign-in cancelled/.test(document.querySelector("[role=dialog] [role=alert]")?.innerText));
    await press(b, "Add", "[role=dialog] footer");
    await b.until(() => /Sign in again/.test(document.querySelector("[role=dialog] [role=alert]")?.innerText));
    assert.equal((await calls(b, "save_account")).length, 0);
    await b.js(() => void (window.__mock.authorize = null));
    await press(b, "Sign in with the browser");
    await b.until(() => window.__mock.authorize);
    await authorized(b);
    await press(b, "Add", "[role=dialog] footer");
    assert.equal((await savedAs(b))[0], "balex@studio.example");
  });
  /** “Sign in again” on a saved OAuth account, with the browser open */
  const signingInAgain = async (b) => {
    await b.load("accounts=2&auth=oauth2");
    await settings(b);
    await press(b, "Sign in again");
    await b.until(() => window.__mock.authorize);
  };
  /** the same as far as the browser, a second time on the same form */
  const anotherSignIn = async (b) => {
    await b.js(() => void (window.__mock.authorize = null));
    await press(b, "Sign in again");
    await b.until(() => window.__mock.authorize);
  };
  const sent = async (b, name) => {
    await b.until((n) => window.__calls.some(([c]) => c === n), name);
    return (await calls(b, name)).map((c) => c.input.signIn);
  };
  const rename = async (b) => {
    await fill(b, "#f-name", "Renamed");
    await press(b, "Save", "[role=dialog] footer");
  };
  ui("a new sign-in on a saved account is saved with it", "dark", async (b) => {
    await signingInAgain(b);
    await authorized(b);
    await press(b, "Save", "[role=dialog] footer");
    assert.deepEqual(await sent(b, "save_account"), [1]);
  });
  ui("a sign-in not saved is discarded on choosing another account", "dark", async (b) => {
    await signingInAgain(b);
    await authorized(b);
    await b.click(".acc-list .acc:nth-child(2)");
    await b.until(() => document.querySelector(".acc-list .acc:nth-child(2)").getAttribute("aria-current") === "true");
    await b.click(".acc-list .acc");
    await b.until(() => document.querySelector(".acc-list .acc").getAttribute("aria-current") === "true");
    assert.deepEqual(await calls(b, "oauth_discard"), [{ accountId: "acc1", signIn: 1 }]);
    await rename(b);
    assert.deepEqual(await sent(b, "save_account"), [null]);
    assert.doesNotMatch(await text(b, "body"), /Discard/);
  });
  ui("a sign-in not saved is discarded on closing Settings", "dark", async (b) => {
    await signingInAgain(b);
    await authorized(b);
    await press(b, "Close", "[role=dialog]");
    await goes(b, "#f-email");
    assert.deepEqual(await calls(b, "oauth_discard"), [{ accountId: "acc1", signIn: 1 }]);
    await settings(b);
    await rename(b);
    assert.deepEqual(await sent(b, "save_account"), [null]);
  });
  ui("a second sign-in that is cancelled keeps the first", "dark", async (b) => {
    await signingInAgain(b);
    await authorized(b);
    await anotherSignIn(b);
    await press(b, "Cancel sign-in");
    await b.until(() => /Sign-in cancelled/.test(document.querySelector("[role=dialog] [role=alert]")?.innerText));
    await press(b, "Save", "[role=dialog] footer");
    assert.deepEqual(await sent(b, "save_account"), [1]);
  });
  ui("leaving during a second sign-in cancels it and discards the first", "dark", async (b) => {
    await signingInAgain(b);
    await authorized(b);
    await anotherSignIn(b);
    await press(b, "Close", "[role=dialog]");
    await goes(b, "#f-email");
    assert.equal((await calls(b, "oauth_cancel")).length, 1);
    assert.deepEqual(await calls(b, "oauth_discard"), [{ accountId: "acc1", signIn: 1 }]);
  });
  ui("the connection check uses the sign-in only until the form is left", "dark", async (b) => {
    await signingInAgain(b);
    await authorized(b);
    await press(b, "Verify", "[role=dialog] footer");
    assert.deepEqual(await sent(b, "test_account"), [1]);
    await b.click(".acc-list .acc:nth-child(2)");
    await b.click(".acc-list .acc");
    await b.until(() => document.querySelector(".acc-list .acc").getAttribute("aria-current") === "true");
    await press(b, "Verify", "[role=dialog] footer");
    await b.until(() => window.__calls.filter(([c]) => c === "test_account").length === 2);
    assert.deepEqual(await sent(b, "test_account"), [1, null]);
  });
  ui("the ring is on the controls of a window, not around it", "dark", async (b) => {
    const ring = () => b.js(() => [document.activeElement.getAttribute("role"), getComputedStyle(document.activeElement).outlineStyle]);
    await b.load("accounts=0");
    assert.deepEqual(await ring(), ["dialog", "none"], "at the first start");
    await b.keys(KEY.tab);
    assert.equal((await ring())[1], "solid", "after Tab");
  });
  ui("the ring shows where the keyboard is, not where the mouse was", "dark", async (b) => {
    await b.load("accounts=1");
    await read(3)(b);
    const ring = () => b.js(() => getComputedStyle(document.activeElement).outlineStyle);
    assert.equal(await ring(), "none");
    await b.keys(KEY.tab);
    assert.equal(await ring(), "solid");
  });
  ui("a box that is off keeps its edge, and has the ring only with the keyboard", "dark", async (b) => {
    await toCalendar(b, "Dentist");
    await ctrl(b, "n");
    await appears(b, ".title-input");
    const box = "[role=dialog] input[type=checkbox]";
    const look = () => b.js((css) => {
      const e = document.querySelector(css);
      return [e === document.activeElement && "focus", e.checked ? "on" : "off", getComputedStyle(e).outlineWidth].filter(Boolean).join(" ");
    }, box);
    assert.equal(await look(), "off 1px");
    for (let i = 0; i < 6 && !(await look()).startsWith("focus"); i++) await b.keys(KEY.tab);
    assert.equal(await look(), "focus off 2px", "reached with Tab");
    await b.click(box);
    await b.click(box);
    await b.keys(KEY.meta);
    assert.equal(await look(), "focus off 1px", "clicked, then Super alone");
  });
});
