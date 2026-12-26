// The screens of the app, one by one: run.mjs checks contrast, names and room in each of them,
// shots.mjs photographs them. `load`: the situation (mock.js); `size`: the window, if not 1320×840.
import { KEY } from "./driver.mjs";

const ctrl = (key) => (b) => b.keys(KEY.ctrl, key);
const row = (n) => `.list .item:nth-of-type(${n})`;
const dialog = () => !!document.querySelector("[role=dialog]");
/** opens the nth message and waits for its body */
export const read = (n = 1) => async (b) => {
  await b.click(row(n));
  await b.until(() => document.querySelector(".reader .plain") || document.querySelector(".reader iframe")?.contentDocument?.body?.childElementCount);
};
/** does a step and waits for what it opens */
const then = async (b, step, selector) => {
  await step(b);
  await b.until((s) => document.querySelector(s), selector);
};
const settings = (tab) => async (b) => {
  await then(b, ctrl(","), ".segmented");
  await b.settle();
  await b.click(`.segmented button:nth-of-type(${tab})`);
  await b.settle();
};
/** clicks the first button with this text or label, in either language */
const press = (b, name) => b.js((n) => {
  const e = [...document.querySelectorAll("button")].find((x) => x.checkVisibility() && new RegExp(`^(${n})`).test((x.getAttribute("aria-label") || x.innerText).trim()));
  e.scrollIntoView({ block: "nearest" });
  e.click();
}, name);
const address = (value) => async (b) => {
  await b.until(() => document.querySelector("#f-email"));
  await b.js((v) => {
    const f = document.querySelector("#f-email");
    f.value = v;
    f.dispatchEvent(new Event("input", { bubbles: true }));
  }, value);
};
const assistant = async (b) => {
  await read()(b);
  await then(b, ctrl("j"), ".panel .setup h2, .panel .chip");
};
/** a new message, still: clicking while it opens would miss */
const composer = async (b) => (await then(b, ctrl("n"), "[role=dialog]"), await b.settle());
const calendar = async (b) => then(b, ctrl("2"), ".hours");
const open = (title) => async (b) => {
  await b.until((t) => {
    const e = [...document.querySelectorAll(".block, .cell .chip")].find((x) => x.innerText.includes(t));
    e?.scrollIntoView({ block: "center" });
    return e && (e.dataset.test = "1");
  }, title);
  await b.click("[data-test]");
  await b.until(() => document.querySelector(".popover"));
};

export const scenes = {
  mail: { run: read() },
  "mail-nothing-open": {},
  "mail-comfortable": { load: "ls.density=comfortable", run: read() },
  "mail-opening": { load: "accounts=1&slow=60000", run: async (b) => (await b.click(row(1)), await b.until(() => document.querySelector(".reader .lines")), await b.wait(400)) },
  "mail-newsletter": { load: "accounts=1&body=newsletter", run: read() },
  "mail-original-colors": { load: "accounts=1&body=newsletter", run: async (b) => (await read()(b), await b.js(() => document.querySelector(".colors button")?.click())) }, // the button is there in the dark theme only
  "mail-plain": { load: "accounts=1", run: read(4) },
  "mail-attachment": { load: "accounts=1", run: read(3) },
  "mail-several": { run: async (b) => (await b.click(row(2)), await b.click(row(5), { holding: KEY.shift })) },
  "mail-menu": {
    run: async (b) => {
      await then(b, () => b.menu(row(3)), ".ctx");
      await b.settle();
      const [x, y] = await b.js(() => {
        const r = [...document.querySelectorAll(".ctx .it")].find((i) => i.querySelector("svg:last-child") && /^(Move to|Sposta in)/.test(i.innerText.trim()) && !/Junk|indesiderata/i.test(i.innerText)).getBoundingClientRect();
        return [r.x + 30, r.y + 10];
      });
      await b.move(x, y);
      await b.until(() => document.querySelectorAll(".ctx").length > 1);
    },
  },
  "folder-color": { run: async (b) => (await then(b, () => b.menu(".sidebar .section.toggle"), ".ctx"), await b.keys(KEY.down), await b.keys(KEY.right), await b.until(() => document.querySelectorAll(".ctx").length > 1)) },
  "mail-not-loaded": { load: "accounts=1&failget=999", run: async (b) => then(b, () => b.click(row(2)), ".reader [role=alert], .reader .failed, .reader .empty button") },
  "mail-not-up-to-date": { load: "offline=all", run: async (b) => b.until(() => document.querySelector(".list .stale")) },
  "mail-list-not-loaded": { load: "offline=all&nocache=all", run: async (b) => b.until(() => document.querySelector(".list [role=alert]")) },
  "mail-one-account": { run: async (b) => (await b.click(".rail .acct"), await read()(b)) },
  "mail-categories": { load: "triage=1", run: async (b) => (await b.until(() => document.querySelector(".fchip")), await read()(b)) },
  "mail-search": {
    run: async (b) => {
      await ctrl("f")(b);
      await b.type("mara");
      // the results, not the list that is there while typing; the live region is empty until they are all in
      await b.until(() => {
        const rows = [...document.querySelectorAll(".list .item")];
        return rows.length && rows.every((r) => /mara/i.test(r.textContent)) && document.querySelector(".list [role=status]")?.textContent !== "";
      });
    },
  },
  "mail-search-none": { run: async (b) => (await ctrl("f")(b), await b.type("zzzz"), await b.until(() => !document.querySelector(".list .item, .list .spinner"))) },
  "mail-small-window": { size: [940, 560], run: read() },
  assistant: {
    run: async (b) => {
      await assistant(b);
      await b.click(".panel .chip");
      await b.until(() => document.querySelector(".panel .card .actions"));
    },
  },
  "assistant-not-set-up": { load: "ai=none", run: assistant },
  "assistant-incomplete": { load: "ai=empty", run: assistant },
  "assistant-no-program": { load: "ai=missing", run: assistant },
  "assistant-no-isolation": { load: "sandbox=0", run: assistant },
  "assistant-failed": { load: "ai=error", run: async (b) => (await assistant(b), await then(b, () => b.click(".panel .chip"), ".panel .error")) },
  "assistant-key-not-accepted": { load: "ai=service&key=bad", run: assistant },
  "assistant-service-unreachable": { load: "ai=service&net=0", run: assistant },
  "assistant-small-window": { size: [940, 560], run: assistant },
  palette: { run: async (b) => (await read()(b), await then(b, ctrl("k"), ".palette .item")) },
  composer: { run: async (b) => (await read()(b), await then(b, ctrl("r"), "[role=dialog]")) },
  "composer-attachments": { run: async (b) => (await composer(b), await b.click(".sheet header .tb-btn"), await b.until(() => document.querySelector(".sheet .file"))) },
  "composer-rewrite": { run: async (b) => (await composer(b), await b.click(".sheet .body"), await b.type("hello"), await then(b, () => b.click(".ai-chip[aria-haspopup]"), ".ctx")) },
  "composer-ai-not-set-up": { load: "ai=none", run: async (b) => (await composer(b), await then(b, () => b.click(".ai-chip"), ".sheet .line")) },
  "composer-closing": { run: async (b) => (await composer(b), await b.type("mara"), await then(b, () => b.keys(KEY.esc), ".closing")) },
  "settings-account": { run: settings(1) },
  "settings-assistant": { run: settings(2) },
  "settings-assistant-not-set-up": { load: "ai=none", run: settings(2) },
  "settings-assistant-no-program": { load: "ai=missing", run: settings(2) },
  "settings-assistant-service": { load: "ai=service", run: async (b) => (await settings(2)(b), await b.until(() => document.querySelector(".provider .state.good"))) },
  "settings-assistant-key-not-accepted": { load: "ai=service&key=bad", run: async (b) => (await settings(2)(b), await b.until(() => document.querySelector(".provider .problem"))) },
  "settings-assistant-add": { load: "ai=none", run: async (b) => (await settings(2)(b), await b.click(".add .btn"), await b.until(() => document.querySelector(".menu button")), await b.js(() => document.querySelector(".menu").scrollIntoView())) },
  "settings-general": { run: settings(3) },
  "settings-diagnostics": { run: async (b) => (await settings(3)(b), await press(b, "Show diagnostics|Mostra"), await b.until(() => document.querySelector(".diag"))) },
  "settings-new-version": { load: "update=1", run: async (b) => (await settings(3)(b), await press(b, "Check for updates|Controlla"), await b.until(() => document.querySelector(".found"))) },
  "settings-mail": { run: settings(4) },
  "toast-undo": { run: async (b) => (await read()(b), await then(b, () => b.keys("e"), ".toast .undo")) },
  "undo-send": {
    load: "ls.undoSend=30",
    run: async (b) => {
      await read()(b);
      await then(b, ctrl("r"), "[role=dialog]");
      await b.settle();
      await then(b, () => b.keys(KEY.ctrl, KEY.enter), ".toast.leaving");
    },
  },
  "palette-search": { run: async (b) => (await read()(b), await then(b, ctrl("k"), ".palette .item"), await b.type("mara")) },
  "calendar-menu": { run: async (b) => (await calendar(b), await b.until(() => document.querySelector(".block")), await b.js(() => document.querySelector(".block").scrollIntoView({ block: "center" })), await then(b, () => b.menu(".block"), ".ctx")) },
  "sidebar-hidden": { run: async (b) => (await read()(b), await b.keys(KEY.ctrl, "b")) },
  "new-version": { load: "update=1", run: async (b) => (await scenes["settings-new-version"].run(b), await then(b, () => b.keys(KEY.esc), ".update")) },
  "link": { run: async (b) => (await read()(b), await then(b, () => b.js(() => window.__emit("mail://open-link", "https://cedarbooks.example/new")), "[role=dialog]")) },
  "link-suspect": { run: async (b) => (await read()(b), await then(b, () => b.js(() => window.__emit("mail://open-link", "http://xn--cedarbooks-x.example/new")), "[role=alertdialog]")) },
  "calendar-week": { run: calendar },
  "calendar-day": { run: async (b) => (await calendar(b), await b.keys("d")) },
  "calendar-month": { run: async (b) => (await calendar(b), await then(b, () => b.keys("m"), ".cell")) },
  "calendar-event": { run: async (b) => (await calendar(b), await open("Poster")(b)) },
  "calendar-series": { run: async (b) => (await calendar(b), await open("Stand-up")(b), await b.click(".popover .btn.danger")) },
  "calendar-delete": { run: async (b) => (await calendar(b), await open("Dentist")(b), await then(b, () => b.keys(KEY.del), "[role=alertdialog]")) },
  "calendar-editor": { run: async (b) => (await calendar(b), await then(b, ctrl("n"), ".title-input")) },
  "calendar-offline": { load: "offline=all", run: async (b) => (await ctrl("2")(b), await b.until(() => document.querySelector(".cal-error"))) },
  "first-run-gmail": { load: "accounts=0", run: async (b) => (await address("alex@gmail.com")(b), await b.until(() => document.querySelector(".setup"))) },
  "first-run-outlook": { load: "accounts=0", run: async (b) => (await address("alex@outlook.com")(b), await b.until(() => document.querySelector(".setup"))) },
  "first-run": { load: "accounts=0", run: async (b) => b.until(dialog) },
};
