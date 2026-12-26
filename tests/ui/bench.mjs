// Starts what the UI tests need and takes it down again: the interface, built with a fake backend
// (mock.js) and served with the app's own CSP; a screen nobody sees (kwin_wayland --virtual); and
// WebKitGTK's test browser, the same engine as the app on Linux. It has its own home folder and
// D-Bus session: nothing opens on your screen, and your mail and settings are not involved.
import { spawn, spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { build, preview } from "vite";
import { open } from "./driver.mjs";

export const repo = fileURLToPath(new URL("../..", import.meta.url));
/** what the tests leave: pictures, logs, the built interface (ignored by git) */
export const out = repo + "tests/ui/out/";

const BROWSER = ["/usr/lib/webkit2gtk-4.1/MiniBrowser", "/usr/libexec/webkit2gtk-4.1/MiniBrowser", "/usr/lib/x86_64-linux-gnu/webkit2gtk-4.1/MiniBrowser"].find(existsSync);
const has = (program) => spawnSync("which", [program]).status === 0;
/** What is not installed, or null if the tests can run. */
export const missing = () => [!BROWSER && "WebKitGTK's MiniBrowser", ...["WebKitWebDriver", "kwin_wayland", "dbus-run-session"].map((p) => !has(p) && p)].filter(Boolean).join(", ") || null;

/** A session bus that starts nothing by itself: no portal, no keyring, no file system mounted in our folder. */
const busConfig = (dir) => `<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir=${dir}</listen>
  <policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy>
</busconfig>`;

const freePort = () => new Promise((ok) => {
  const s = createServer().listen(0, "127.0.0.1", () => {
    const { port } = s.address();
    s.close(() => ok(port));
  });
});

/** The version to try: this one, or another checkout to compare with (its node_modules must be there). */
const source = process.env.UI_SOURCE ? resolve(process.env.UI_SOURCE) + "/" : repo;

/** The interface as in a release, plus the fake backend. */
async function serve() {
  const app = `${out}app${source === repo ? "" : "-other"}`;
  await build({
    root: source, configFile: source + "vite.config.js", logLevel: "warn", build: { outDir: app, emptyOutDir: true },
    plugins: [{ name: "fake-backend", transformIndexHtml: { order: "post", handler: () => [{ tag: "script", attrs: { src: "/mock.js" }, injectTo: "head-prepend" }] } }],
  });
  copyFileSync(repo + "tests/ui/mock.js", app + "/mock.js");
  const { csp } = JSON.parse(readFileSync(repo + "src-tauri/tauri.conf.json", "utf8")).app.security;
  const server = await preview({ root: repo, logLevel: "warn", build: { outDir: app }, preview: { host: "127.0.0.1", port: await freePort(), headers: { "Content-Security-Policy": csp } } });
  return { url: server.resolvedUrls.local[0], close: () => server.close() };
}

/**
 * `windows` of each theme ("dark", "light"), 1320×840 as the app opens.
 * take(theme) waits for a free one, give(window) puts it back.
 */
export async function bench({ dark = 1, light = 1 } = {}) {
  mkdirSync(out, { recursive: true });
  // not in `out`: the path of a socket may have 107 characters at most, and the repository may be deep
  const home = mkdtempSync(tmpdir() + "/yata-ui-");
  mkdirSync(home + "/run", { recursive: true });
  chmodSync(home + "/run", 0o700);
  writeFileSync(home + "/bus.conf", busConfig(home + "/run"));
  const windows = await Promise.all([...Array(dark).fill("dark"), ...Array(light).fill("light")].map(async (theme) => ({ theme, port: await freePort() })));

  const log = openSync(out + "bench.log", "w");
  const { WAYLAND_DISPLAY: _w, DISPLAY: _d, ...env } = process.env;
  const session = spawn("dbus-run-session", ["--config-file", home + "/bus.conf", "--", "bash", "-c", `
    kwin_wayland --virtual --width 1920 --height 1200 --socket yata-ui --no-lockscreen --no-global-shortcuts &
    for i in $(seq 100); do [ -S "$XDG_RUNTIME_DIR/yata-ui" ] && break; sleep 0.1; done
    export WAYLAND_DISPLAY=yata-ui
    ${windows.map((w) => `GTK_THEME=Adwaita${w.theme === "dark" ? ":dark" : ""} WebKitWebDriver --port=${w.port} &`).join("\n")}
    wait`], {
    detached: true, stdio: ["ignore", log, log],
    env: {
      ...env, HOME: home, XDG_RUNTIME_DIR: home + "/run", XDG_CONFIG_HOME: home + "/config", XDG_CACHE_HOME: home + "/cache", XDG_DATA_HOME: home + "/data", XDG_STATE_HOME: home + "/state",
      GDK_BACKEND: "wayland", GTK_USE_PORTAL: "0", NO_AT_BRIDGE: "1", LANG: "en_US.UTF-8", LIBGL_ALWAYS_SOFTWARE: "1", WEBKIT_DISABLE_DMABUF_RENDERER: "1",
    },
  });
  const kill = () => {
    try {
      process.kill(-session.pid, "SIGKILL"); // the whole group, with no time to write in its home
    } catch {
      /* already gone */
    }
  };
  const clean = () => rmSync(home, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  // also when interrupted, or when a window did not open
  process.once("exit", () => (kill(), clean()));
  for (const signal of ["SIGINT", "SIGTERM"]) process.once(signal, () => process.exit(1));

  const serving = serve();
  const deadline = Date.now() + 10_000;
  let closed = false;
  /** Leaves nothing open: what stays open keeps the process of the tests alive. */
  const close = async () => {
    closed = true;
    const gone = session.exitCode === null && session.signalCode === null && new Promise((ok) => session.once("exit", ok));
    kill();
    await gone;
    await serving.then((site) => site.close(), () => {}); // it may still be building
    clean();
  };

  const [site] = await Promise.all([
    serving,
    ...windows.map(async (w) => {
      while (!closed) {
        if (await fetch(`http://127.0.0.1:${w.port}/status`, { signal: AbortSignal.timeout(2000) }).then((r) => r.ok, () => false)) break;
        if (Date.now() > deadline) throw new Error(`the browser driver did not start: see ${out}bench.log`);
        await new Promise((r) => setTimeout(r, 50));
      }
      Object.assign(w, await open(w.port, { binary: BROWSER, args: ["--automation"] }).catch((e) => {
        throw new Error(`${e.message}: see ${out}bench.log`);
      }));
      await w.resize(1320, 840);
      /** Loads the app in the situation described (mock.js), and waits until it can be used. */
      w.load = async (situation = "") => {
        await w.go(`${site.url}?${situation}`);
        await w.until(() => document.querySelectorAll(".list .item").length > 3 || document.querySelector(".hours, .cell, .rail ~ * [role=dialog], [role=dialog], .list [role=alert]"));
      };
    }),
  ]).catch(async (e) => {
    await close();
    throw e;
  });

  const idle = [...windows], queue = [];
  return {
    url: site.url,
    take: (theme) => new Promise((ok) => {
      const at = idle.findIndex((w) => w.theme === theme);
      if (at >= 0) ok(idle.splice(at, 1)[0]);
      else queue.push({ theme, ok });
    }),
    give(w) {
      const at = queue.findIndex((x) => x.theme === w.theme);
      if (at >= 0) queue.splice(at, 1)[0].ok(w);
      else idle.push(w);
    },
    /** Closes every window but one of this theme, which gets the keyboard. */
    async alone(theme) {
      const kept = idle.find((w) => w.theme === theme);
      const others = idle.filter((w) => w !== kept);
      idle.splice(0, idle.length, kept);
      await Promise.all(others.map((w) => w.close()));
      return kept;
    },
    async stop() {
      await Promise.all(windows.map((w) => w.close().catch(() => {})));
      await close();
    },
  };
}
