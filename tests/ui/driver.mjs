// A small W3C WebDriver client, enough for WebKitGTK (the engine of the app on Linux).
export const KEY = { shift: "\uE008", ctrl: "\uE009", alt: "\uE00A", meta: "\uE03D", tab: "\uE004", enter: "\uE007", esc: "\uE00C", up: "\uE013", down: "\uE015", left: "\uE012", right: "\uE014", home: "\uE011", end: "\uE010", del: "\uE017", back: "\uE003", pageDown: "\uE00F", f5: "\uE035" };

/** Opens a window through the driver at `port`. */
export async function open(port, { binary, args }) {
  const call = async (method, path, body, signal) => {
    const r = await fetch(`http://127.0.0.1:${port}${path}`, { signal, method, body: body && JSON.stringify(body), headers: { "content-type": "application/json" } });
    const { value } = await r.json();
    if (value?.error) throw new Error(`${path.replace(/\/session\/[^/]+/, "")}: ${value.error}: ${value.message}`);
    return value;
  };
  const { sessionId } = await call("POST", "/session", { capabilities: { alwaysMatch: { "webkitgtk:browserOptions": { binary, args } } } }, AbortSignal.timeout(30_000))
    .catch((e) => { throw e.name === "TimeoutError" ? new Error("the browser driver did not open a window in 30 seconds") : e; });
  const post = (path, body = {}) => call("POST", `/session/${sessionId}${path}`, body);
  const mouse = (...actions) => post("/actions", { actions: [{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions }] });

  const b = {
    go: (url) => post("/url", { url }),
    /** Runs a function in the page: only its arguments go with it. */
    js: (f, ...args) => post("/execute/sync", { script: `return (${f}).apply(null, arguments)`, args }),
    wait: (ms) => new Promise((r) => setTimeout(r, ms)),
    /** Waits until the function gives something true in the page, and returns it. */
    async until(f, ...args) {
      for (const end = Date.now() + 6000; ; await b.wait(25)) {
        const found = await b.js(f, ...args);
        if (found) return found;
        if (Date.now() > end) throw new Error(`waited in vain for ${f} ${JSON.stringify(args)}`);
      }
    },
    /** Waits for what moves to stop (only the spinners go on), and for the page to be drawn after that. */
    async settle() {
      await b.wait(60);
      await b.until(() => document.getAnimations().every((a) => a.playState !== "running" || a.effect.getTiming().iterations === Infinity));
      await b.js(() => ((window.__drawn = false), requestAnimationFrame(() => requestAnimationFrame(() => (window.__drawn = true))), 0));
      await b.until(() => window.__drawn);
    },
    /** Asks until the window has that size, and keeps it: one that has just opened may ignore the first request. */
    async resize(width, height) {
      for (let i = 0, right = 0; right < 3; i++) {
        if (i % 20 === 0) await post("/window/rect", { width, height });
        const [w, h] = await b.js(() => [innerWidth, innerHeight]);
        // the browser has a bar of its own, some 40 px high
        right = w === width && h <= height && h > height - 60 ? right + 1 : 0;
        if (i > 200) throw new Error(`the window stays ${w}×${h} instead of ${width}×${height}`);
        await b.wait(20);
      }
    },
    find: (css) => post("/element", { using: "css selector", value: css }),
    async click(css, { holding } = {}) {
      const target = await b.find(css);
      const rest = { type: "pause", duration: 0 };
      await post("/actions", {
        actions: [
          ...(holding ? [{ type: "key", id: "keys", actions: [{ type: "keyDown", value: holding }, rest, rest, rest, { type: "keyUp", value: holding }] }] : []),
          { type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions: [...(holding ? [rest] : []), { type: "pointerMove", duration: 0, x: 0, y: 0, origin: target }, { type: "pointerDown", button: 0 }, { type: "pointerUp", button: 0 }] },
        ],
      });
    },
    /**
     * Opens a right-click menu: the mouse goes there, and the menu's event is sent. The driver's own right
     * click lets go of the wrong button: for the page the right one stays down for good, and later clicks
     * give no pointerdown.
     */
    async menu(css) {
      const at = await b.js((s) => {
        const r = document.querySelector(s).getBoundingClientRect();
        return [r.x + r.width / 2, r.y + r.height / 2];
      }, css);
      await b.move(...at);
      await b.js((clientX, clientY) => {
        document.elementFromPoint(clientX, clientY).dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, button: 2, clientX, clientY }));
      }, ...at);
    },
    move: (x, y) => mouse({ type: "pointerMove", duration: 0, x: Math.round(x), y: Math.round(y) }),
    wheel: (x, y, deltaY) => post("/actions", { actions: [{ type: "wheel", id: "wheel", actions: [{ type: "scroll", x: Math.round(x), y: Math.round(y), deltaX: 0, deltaY, duration: 0 }] }] }),
    /** Keys pressed together, then released: keys(KEY.ctrl, "k"). */
    keys: (...keys) => post("/actions", { actions: [{ type: "key", id: "keys", actions: [...keys.map((value) => ({ type: "keyDown", value })), ...keys.toReversed().map((value) => ({ type: "keyUp", value }))] }] }),
    async type(text) {
      for (const c of text) await b.keys(c);
    },
    /** The window as a PNG. */
    shot: async () => Buffer.from(await call("GET", `/session/${sessionId}/screenshot`), "base64"),
    close: () => call("DELETE", `/session/${sessionId}`),
  };
  return b;
}
