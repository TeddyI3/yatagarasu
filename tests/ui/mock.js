// A fake Tauri backend for the UI tests: invented accounts, mail and events, no network.
// Loaded before the app (bench.mjs). What the app asked for is in window.__calls, page errors in
// window.__errors, the state in window.__mock; window.__emit(event, payload) sends a backend event.
//
// The query string picks the situation:
//   accounts=0|1|2      how many accounts (2)          n=<rows>          messages in the inbox (45)
//   auth=oauth2         the saved accounts sign in with OAuth2 (client ID "client")
//   folders=many        60 more folders                body=<kind>       body of the newest message
//   slow=<ms>           time to load a message         failget=<uid>     a message that does not load
//   ai=ok|none|empty|missing|error|service             sandbox=0         no bubblewrap
//   key=good|bad|none   key of the service (ai=service)   net=0          the service cannot be reached
//   cli=none            no AI program installed        inline=slow       images that never arrive
//   sendfails=1         a message that waited (undo send) does not leave
//   offline=<ids|all>   accounts whose server does not answer (after window.__mock.latency ms, 120)
//   nocache=<ids|all>   accounts of which nothing is saved here       unsaved=<folder>   a folder never opened
//   triage=1            messages already sorted by AI  update=1         a new version to install
//   lang=it             language                       ls.<key>=<value>  localStorage before the start
(() => {
  const q = new URLSearchParams(location.search);
  if (q.get("show")) window.__YATA_SHOW__ = q.get("show");
  if (q.get("lang")) window.__YATA_LANG__ = q.get("lang");
  if (q.get("reset") !== "0") localStorage.clear();
  for (const [k, v] of q) if (k.startsWith("ls.")) localStorage.setItem(k.slice(3), v);
  const calls = (window.__calls = []);
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));

  // ---------- accounts and folders ----------
  const account = (id, name, email) => ({
    id, name, email, username: email,
    imapHost: "imap.example.com", imapPort: 993, imapSecurity: "tls",
    smtpHost: "smtp.example.com", smtpPort: 465, smtpSecurity: "tls",
    signature: "", hasSecret: true, secretFallback: false,
    ...(q.get("auth") === "oauth2"
      ? { auth: "oauth2", oauth: { provider: "google", clientId: "client", clientSecret: null, authUrl: "", tokenUrl: "", scope: "" } }
      : { auth: "password", oauth: null }),
  });
  const accounts = [account("acc1", "Alex Doe", "alex@example.com"), account("acc2", "Studio", "alex@studio.example")].slice(0, Number(q.get("accounts") ?? 2));
  const folder = (path, role, unread = 0, depth = 0) => ({ path, name: path.split("/").pop(), delimiter: "/", role, unread, depth });
  const many = q.get("folders") === "many" ? Array.from({ length: 60 }, (_, i) => folder("Project " + String(i + 1).padStart(2, "0"), null)) : [];
  const usual = (unread) => [folder("INBOX", "inbox", unread), folder("Drafts", "drafts"), folder("Sent", "sent"), folder("Archive", "archive")];
  const folders = {
    acc1: [...usual(3), folder("Archive/2025", null, 0, 1), folder("Junk", "junk"), folder("Trash", "trash"), folder("Receipts", null, 1), folder("Travel", null), ...many],
    acc2: [...usual(1), folder("Junk", "junk"), folder("Trash", "trash"), folder("Clients", null)],
  };

  // ---------- mail ----------
  const swatches = ["#808080", "#7f7f7f", "#a0a0a0", "#888", "#6b7280", "#9ca3af", "#cbd5e1", "#e5e7eb", "#22c55e", "#ffcc00", "#0ea5e9", "#7c3aed"];
  const html = {
    person: `<div dir="ltr">Hi Alex,<br><br>are you free for lunch on Thursday? I found a place near the station.<br><br>Mara<br><blockquote>On Monday you wrote:<br>We should catch up soon.</blockquote><p>Menu: <a href="https://lunch.example/menu">lunch.example/menu</a></p></div>`,
    newsletter: `<html><head><style>.hero{background:#fff8ee;color:#333}.btn{background-color:#e4572e;color:#fff;padding:10px 18px;border-radius:6px;text-decoration:none}</style></head><body bgcolor="#f4f4f4" style="background:#f4f4f4;margin:0"><table width="100%" bgcolor="#f4f4f4"><tr><td align="center"><table width="560" bgcolor="#ffffff" style="background:#ffffff;border:1px solid #dddddd"><tr><td class="hero" style="padding:24px"><h1 style="color:#1a1a1a;font-family:Georgia">This week at Cedar Books</h1><p style="color:#555555">Twelve new arrivals, a reading on Saturday, and free coffee.</p><p><a class="btn" href="https://cedarbooks.example/new">See the shelf</a></p></td></tr><tr><td style="padding:16px;background:#e6f0ff;color:#003366">Saturday 18:00: reading and questions</td></tr><tr><td style="padding:16px"><font color="#999999" size="2">You get this because you subscribed. <a href="https://cedarbooks.example/u">Unsubscribe</a></font></td></tr></table></td></tr></table><img src="https://cedarbooks.example/pixel.png" width="1" height="1"></body></html>`,
    outlook: `<html><head><style>p.MsoNormal{margin:0;font-family:Calibri;color:black}span.E{color:windowtext}</style></head><body><p class="MsoNormal"><span class="E">Second round attached. The blue is darker now.</span></p><p class="MsoNormal" style="color:#1F497D">Jo</p></body></html>`,
    darkmail: `<html><body style="background:#111827;color:#e5e7eb"><div style="padding:20px;background:#111827"><h2 style="color:#ffffff">Build 418 passed</h2><p style="color:#9ca3af">Took 3 min 12 s.</p></div></body></html>`,
    // the ways of writing a color that once stayed as they were
    named: `<div style="background:ivory;color:darkslategray;padding:12px">ivory + darkslategray</div><div style="background:lightyellow;color:indigo;padding:12px">lightyellow + indigo</div><div style="background:tomato;color:cornsilk;padding:12px">tomato + cornsilk</div>`,
    hsl: `<div style="background:hsl(210, 60%, 96%);color:hsl(210, 60%, 20%);padding:12px">hsl light tile</div><p style="color:hsl(0 0% 10%)">hsl modern text</p>`,
    gradient: `<div style="background-image:linear-gradient(#ffffff,#eeeeee);color:#333333;padding:12px">gradient image</div><div style="background:linear-gradient(90deg,#ff7e5f,#feb47b);color:#ffffff;padding:12px">gradient shorthand</div>`,
    windowtext: `<style>span.E{color:windowtext} p.M{color:black}</style><p class="M"><span class="E">Outlook windowtext</span></p><p style="background:window;color:windowtext">window ground</p>`,
    bodyonly: `<html><body bgcolor="#fdf6e3" text="#073642" style="font-family:Georgia"><p>The body carries the colors.</p></body></html>`,
    bodydark: `<html><body style="background:#111827;color:#e5e7eb;padding:16px"><p>Light text on a dark body.</p><p style="color:#f9fafb">Explicit light text.</p></body></html>`,
    owndark: `<style>.c{background:#ffffff;color:#222222;padding:12px}@media (prefers-color-scheme: dark){.c{background:#101418 !important;color:#e8e8e8 !important}}</style><div class="c">own dark rules</div>`,
    tiles: swatches.map((c) => `<div style="background:${c};color:#111111;padding:6px">dark on ${c}</div><div style="background:${c};color:#ffffff;padding:6px">white on ${c}</div>`).join(""),
    // the sender declares the theme of the page: the engine then puts an opaque white sheet under it
    scheme: `<html><head><meta name="color-scheme" content="light"><style>:root{color-scheme:light;supported-color-schemes:light}</style></head><body style="background-color:#f8f8f8"><p style="color:#333333">declared light</p></body></html>`,
    schemeforced: `<html style="color-scheme:light only !important"><head><style>html:root{color-scheme:light !important}</style></head><body><p style="color:#333333">declared light, with force</p></body></html>`,
    schemedark: `<html><head><style>:root{color-scheme:dark}</style></head><body><p style="color:#333333">declared dark</p></body></html>`,
    // as tall as the window they are in: the frame must not chase them
    vh: `<style>.p{padding-top:5vh}</style><div style="min-height:100vh;padding:20px;background:#eeeeee">full height</div><p class="p">after</p>`,
    full: `<html><head><style>html,body{height:100% !important}body{padding:20px;background:#eeeeee}</style></head><body><table height="100%"><tr><td>an old template</td></tr></table></body></html>`,
    absolute: `<div style="position:absolute;top:0;left:0">at the top</div><div style="position:absolute;top:300px;left:0;height:40px">far below</div>`,
    // a card tens of thousands of pixels high
    long: Array.from({ length: 400 }, (_, i) => `<p>Paragraph ${i + 1}. A line long enough to wrap in the reader, as in any longer letter, and then to go on a little more.</p>`).join(""),
  };
  const senders = [
    ["Mara Lind", "mara@example.net", "Lunch on Thursday?", "person"],
    ["Cedar Books", "news@cedarbooks.example", "This week: 12 new arrivals", "newsletter"],
    ["Jo Park", "jo@studio.example", "Draft of the poster, second round", "outlook"],
    ["Harbour Bank", "no-reply@harbour.example", "Your monthly statement is ready", null],
    ["Ravi Sen", "ravi@example.org", "Re: keys for the flat", "person"],
    ["Tram Pass", "tickets@trampass.example", "Your pass renews on 1 January", "newsletter"],
    ["Nina Ortiz", "nina@example.net", "Photos from the hike", null],
    ["Build Bot", "ci@studio.example", "Build 418 passed", "darkmail"],
  ];
  const texts = {
    "no-reply@harbour.example": "Your statement for December is ready.\n\nSee https://harbour.example/statements\n\n> Quoted line\n> Another",
    "nina@example.net": "Hi Alex,\n\nplain text here: https://example.org/a\n\nNina",
  };
  const now = Math.floor(Date.now() / 1000);
  const fill = (acc, path, count) =>
    Array.from({ length: count }, (_, i) => {
      const [name, address, subject] = senders[i % 8];
      return {
        account: acc, folder: path, uid: 1000 - i, messageId: `${acc}-${path}-${i}@mock`,
        subject: i >= 8 ? `${subject} (${i})` : subject, from: { name, address }, to: [{ name: "Alex Doe", address: "alex@example.com" }],
        date: now - i * 7300 - (acc === "acc2" ? 1500 : 0), preview: "Preview text of the message, one line.",
        seen: i >= (acc === "acc1" ? 3 : 1), flagged: i === 4, answered: i === 5, hasAttachments: i % 8 === 2, size: 4000,
      };
    });
  const boxes = {};
  const size = (path) => (path === "INBOX" ? Number(q.get("n") ?? 45) : path === "Junk" ? 0 : 6);
  const box = (acc, path) => (boxes[`${acc}\0${path}`] ??= fill(acc, path, size(path)));
  const page = (rows, offset = 0, limit = 40) => ({ total: rows.length, messages: structuredClone(rows.slice(offset, offset + limit)) });
  /** moves messages and gives them another uid, as a server does */
  const move = (acc, from, uids, to) => {
    const rows = box(acc, from).filter((m) => uids.includes(m.uid));
    keep(acc, from, (m) => !uids.includes(m.uid));
    let uid = Math.max(5000, ...box(acc, to).map((m) => m.uid));
    boxes[`${acc}\0${to}`] = [...rows.map((m) => ({ ...m, folder: to, uid: ++uid })), ...box(acc, to)].sort((x, y) => y.date - x.date);
  };
  const keep = (acc, path, test) => void (boxes[`${acc}\0${path}`] = box(acc, path).filter(test));

  // ---------- AI ----------
  const provider = (id, name, command) => ({ id, name, kind: "command", endpoint: "", model: "", command, sandbox: true, allow: [], hasKey: false, keyFallback: false });
  const claude = provider("claude", "Claude Code", 'claude -p --tools "" --strict-mcp-config --disable-slash-commands --no-session-persistence');
  const ollama = provider("ollama", "Ollama", "ollama run llama3.2");
  const ai = q.get("ai") ?? "ok";
  const providers = { none: [], empty: [provider("x", "My model", "")], missing: [provider("llm", "llm", "llm -m local")], service: [{ ...provider("openai", "OpenAI", ""), kind: "openai", model: "gpt-mock" }, claude] }[ai] ?? [claude, ollama];
  /** programs on the fake computer: window.__mock.installed.add("llm") installs one */
  const installed = new Set(ai === "missing" || q.get("cli") === "none" ? [] : ["claude", "ollama"]);
  const presets = [
    ["claude", "Claude Code", claude.command, "Anthropic · tools and MCP disabled", true],
    ["codex", "Codex", "codex exec --ephemeral --skip-git-repo-check --sandbox read-only --color never -", "OpenAI · agentic, uses the `codex login` sign-in", false],
    ["gemini", "Gemini CLI", "gemini", "Google · agentic, has its own tools", false],
    ["ollama", "Ollama", ollama.command, "Local model, text only", true],
    ["llm", "llm", "llm", "Any model, text only", true],
  ];
  const services = [
    ["anthropic", "Anthropic", "Claude models, with an API key", true, false, "https://platform.claude.com/settings/keys"],
    ["openai", "OpenAI", "GPT models, with an API key", true, false, "https://platform.openai.com/api-keys"],
    ["gemini", "Google Gemini", "Gemini models, with an API key", true, false, "https://aistudio.google.com/apikey"],
    ["compatible", "OpenAI-compatible", "Any service or local server that speaks like OpenAI: OpenRouter, Mistral, LM Studio, Ollama…", false, true, null],
  ].map(([kind, name, note, needsKey, customAddress, keyPage]) => ({ kind, name, note, needsKey, customAddress, keyPage }));
  /** the keyring: window.__mock.keys.openai = "good" */
  const keys = ai === "service" && q.get("key") !== "none" ? { openai: q.get("key") ?? "good" } : {};
  const config = {
    accounts, providers: providers.map((p) => ({ ...p, hasKey: !!keys[p.id] })), defaultProvider: providers[0]?.id ?? null, aiStyle: "", notifications: true, alerts: true,
    sandboxAvailable: q.get("sandbox") !== "0", platform: "linux", oauthClients: { google: q.get("oauth") === "1", microsoft: q.get("oauth") === "1" },
  };
  /** same answers as `status` in src-tauri/src/ai.rs */
  const statusOf = (p) => {
    const program = p.command.trim().split(/\s+/)[0];
    const as = (state, problem = null) => ({ id: p.id, state, reason: null, problem });
    if (p.kind !== "command") {
      if (p.kind === "compatible" && !p.endpoint) return as("incomplete", "The address of the service is missing");
      if (p.kind !== "compatible" && !keys[p.id]) return as("incomplete", "The API key is missing");
      return p.model ? as("checking") : as("incomplete", "No model chosen");
    }
    if (!program) return as("incomplete", "Empty command");
    if (p.sandbox && !config.sandboxAvailable) return as("unavailable", "Isolation requested but bubblewrap is not available: install the “bubblewrap” package or turn off isolation for this provider in the settings");
    if (!installed.has(program)) return as("unavailable", `Program “${program}” not found`);
    return as("available");
  };
  /** same as `check` in src-tauri/src/ai/api.rs */
  const checkOf = async (p) => {
    const now = statusOf(p);
    if (now.state !== "checking") return now;
    await wait(80);
    const bad = (reason, problem) => ({ id: p.id, state: "unavailable", reason, problem });
    if (!window.__mock.online) return bad("unreachable", "Cannot reach the service: check the connection, and that the service is running");
    if (keys[p.id] === "bad") return bad("auth", `${p.name} did not accept the API key: check it in the settings, or create a new one`);
    if (p.model === "gone") return bad("model", `The model “gone” is not available on ${p.name}: choose another one in the settings`);
    return { ...now, state: "available" };
  };
  const answer = async (id, text, p) => {
    if (ai === "error") {
      await wait(60);
      return window.__emit("ai://done", { id, ok: false, error: "Claude Code stopped with an error (code 1)", detail: "Error: not logged in. Please run login first." });
    }
    const found = p && p.kind !== "command" ? await checkOf(p) : null;
    if (found?.problem) return window.__emit("ai://done", { id, ok: false, error: found.problem, detail: null });
    for (const word of text.split(/(?<= )/)) {
      await wait(10);
      window.__emit("ai://chunk", { id, text: word, err: false });
    }
    window.__emit("ai://done", { id, ok: true, error: null });
  };

  // ---------- calendar ----------
  const HOUR = 3600e3;
  const today = new Date().setHours(0, 0, 0, 0);
  const calendars = [["work", "Work", "#0a84ff"], ["home", "Home", "#34c759"], ["sun", "Sunny", "#ffcc00"], ["hol", "Holidays", "#ff9500"]].map(([id, name, color]) => ({
    account: "acc1", url: "https://cal.example/" + id, name, color, readOnly: id === "hol",
  }));
  const event = (id, calendar, title, day, hour, hours, more = {}) => {
    const start = today + (day * 24 + hour) * HOUR;
    return {
      id, account: "acc1", calendar: "https://cal.example/" + calendar, href: "/" + id, etag: "1", uid: id, title, location: null, notes: null,
      start, end: start + hours * HOUR, allDay: false, recurring: false, occurrence: start, url: null, conference: null, organizer: null, attendees: [], ...more,
    };
  };
  const guest = (name, email, status) => ({ name, email, status });
  let events = [
    event("e1", "work", "Stand-up", 0, 9, 0.5, { recurring: true }),
    event("e2", "work", "Poster review", 0, 11, 1.5, {
      location: "Room 2", conference: "https://meet.google.com/abc-defg-hij", organizer: guest("Jo Park", "jo@studio.example", "accepted"),
      attendees: [guest("Ravi Sen", "ravi@example.org", "accepted"), guest("Nina Ortiz", "nina@example.net", "pending")],
    }),
    event("e3", "sun", "Picnic", 1, 13, 2),
    event("e4", "home", "Dentist", 0, 15, 1),
    event("e5", "home", "Yoga", 2, 18, 1),
    event("e6", "hol", "Public holiday", 1, 0, 24, { allDay: true }),
    event("e7", "sun", "Sunny all day", 0, 0, 24, { allDay: true }),
    event("e8", "work", "Planning", -1, 10, 2),
  ];

  /** ?daemon=running|paused|error|stopped, ?tray=0 for a desktop without one */
  const daemon = (state) => ({ backend: "systemd", enabled: state !== "stopped", running: state !== "stopped", state, detail: state === "error" ? "Not connected: Studio" : "", tray: q.get("tray") !== "0" });

  const calendarErrors = () => accounts.filter((a) => among(window.__mock.offline, a.id)).map((a) => ({ account: a.id, message: "Could not resolve caldav.example.com" }));

  // ---------- commands ----------
  const nothing = async () => null;
  let signIns = 0;
  /** ?name=acc1,acc2 or ?name=all; window.__mock.offline = "" brings the servers back */
  const among = (names, id) => names === "all" || names.split(",").includes(id);
  const server = async (id) => {
    if (window.__mock.latency) await wait(window.__mock.latency);
    if (!among(window.__mock.offline, id)) return;
    await wait(120);
    throw "Could not resolve imap.example.com";
  };
  const saved = (id, path) => !among(q.get("nocache") ?? "", id) && path !== q.get("unsaved");
  const list = async ({ account: a, folder: f, offset, limit }) => page(box(a, f), offset, limit);
  const command = {
    bootstrap: async () => ({
      config: structuredClone(config),
      folders: Object.fromEntries(accounts.filter((a) => saved(a.id)).map((a) => [a.id, structuredClone(folders[a.id])])),
      inbox: Object.fromEntries(accounts.filter((a) => saved(a.id)).map((a) => [a.id, page(box(a.id, "INBOX"))])),
    }),
    get_config: async () => structuredClone(config),
    list_folders: async ({ account: a }) => (await server(a), structuredClone(folders[a])),
    cached_folders: async ({ account: a }) => (saved(a) ? structuredClone(folders[a]) : null),
    folder_unread: async ({ account: a, path }) => box(a, path).filter((m) => !m.seen).length,
    cached_messages: async (args) => (saved(args.account, args.folder) ? list(args) : null),
    list_messages: async (args) => (await server(args.account), list(args)),
    search_local: async ({ account: a, folder: f, query }) => {
      const rows = box(a, f).filter((m) => (m.subject + m.from.name + m.from.address).toLowerCase().includes(query.toLowerCase()));
      return page(rows, 0, rows.length);
    },
    search_messages: async (args) => (await wait(150), await server(args.account), command.search_local(args)),
    cached_thread: async ({ ids }) => (ids.some((i) => i.endsWith("INBOX-0@mock")) ? page(box("acc1", "Sent"), 0, 2).messages : []),
    thread_messages: async () => [],
    get_message: async ({ account: a, folder: f, uid }) => {
      await wait(Number(q.get("slow") ?? 0));
      if (uid === Number(q.get("failget"))) throw "Connection to imap.example.com timed out";
      const m = box(a, f).find((x) => x.uid === uid);
      if (!m) throw "Message not found";
      m.seen = true;
      const kind = uid === 1000 && q.get("body") ? q.get("body") : senders.find((s) => s[1] === m.from.address)[3];
      return {
        ...m, inReplyTo: null, draft: f === "Drafts", replyTo: [], cc: [], references: [], html: html[kind] ?? null, text: texts[m.from.address] ?? "Hi Alex", senderVerified: true,
        attachments: m.hasAttachments ? [{ index: 0, name: "poster-v2.pdf", mime: "application/pdf", size: 481000 }] : [],
        inline: q.get("inline") === "slow" ? [{ cid: "a", mime: "image/png" }] : [],
      };
    },
    set_flag: async ({ account: a, folder: f, uid, flag, on }) => void box(a, f).filter((m) => m.uid === uid).forEach((m) => (m[flag] = on)),
    set_flags: async ({ account: a, folder: f, uids, flag, on }) => void box(a, f).filter((m) => uids.includes(m.uid)).forEach((m) => (m[flag] = on)),
    move_message: async ({ account: a, folder: f, uid, target }) => move(a, f, [uid], target),
    move_messages: async ({ account: a, folder: f, uids, target }) => move(a, f, uids, target),
    undo_move: async ({ account: a, folder: f, target, ids }) => {
      const uids = box(a, target).filter((m) => ids.includes(m.messageId)).map((m) => m.uid);
      move(a, target, uids, f);
      return uids.length;
    },
    delete_message: async ({ account: a, folder: f, uid }) => keep(a, f, (m) => m.uid !== uid),
    ensure_archive: async ({ account: a }) => folders[a],
    triage_get: async ({ keys }) => (q.get("triage") ? keys.slice(0, 12).map((k, i) => ({ ...k, cat: ["important", "action", "personal", "work", "notification", "newsletter", "promotion"][i % 7], why: "from a person you write to" })) : []),
    calendar_list: async () => ({ calendars: calendars.filter((c) => !among(window.__mock.offline, c.account)), errors: calendarErrors() }),
    calendar_events: async () => ({ events: among(window.__mock.offline, "acc1") ? [] : structuredClone(events), errors: calendarErrors() }),
    update_check: async () => (q.get("update") ? { version: "9.9.9", current: "0.0.0", notes: "What is new, in a few lines.\n\n- the first thing\n- the second thing\n- the third thing" } : null),
    calendar_delete: async ({ href }) => void (events = events.filter((e) => e.href !== href)),
    ai_presets: async () => presets.map(([id, name, cmd, note, textOnly]) => ({ id, name, command: cmd, note, textOnly, installed: installed.has(cmd.split(" ")[0]) })),
    ai_status: async () => config.providers.map(statusOf),
    ai_services: async () => structuredClone(services),
    ai_check: async ({ providerId }) => checkOf(config.providers.find((p) => p.id === providerId)),
    ai_models: async ({ providerId }) => {
      const p = config.providers.find((x) => x.id === providerId);
      const found = await checkOf({ ...p, model: "any" });
      if (found.problem) throw found.problem;
      return ["gpt-mock", "gpt-mock-mini"];
    },
    ai_run: async ({ id, providerId }) => {
      if (!config.providers.length) throw "No AI provider configured";
      const p = config.providers.find((x) => x.id === (providerId ?? config.defaultProvider)) ?? config.providers[0];
      await answer(id, "Mara asks if you are free for lunch on Thursday, near the station.", p);
    },
    ai_test: async ({ id, providerId }) => answer(id, "OK", config.providers.find((p) => p.id === providerId)),
    save_ai_settings: async ({ settings: { keys: typed, ...settings } }) => {
      for (const old of config.providers) {
        const now = settings.providers.find((p) => p.id === old.id);
        if (!now || now.kind !== old.kind || now.endpoint !== old.endpoint) delete keys[old.id];
      }
      for (const [id, key] of Object.entries(typed)) if (key) keys[id] = key; else delete keys[id];
      Object.assign(config, settings);
      config.providers = settings.providers.map((p) => ({ ...p, hasKey: !!keys[p.id] }));
    },
    save_preferences: async ({ notifications }) => void (config.notifications = notifications),
    save_draft: async () => (await wait(Number(q.get("slowsend") ?? 0)), { folder: "Drafts", uid: 77 }),
    send_message: async () => (await wait(Number(q.get("slowsend") ?? 0)), null),
    hold_message: async () => void (window.__mock.held = true),
    release_message: async () => {
      window.__mock.held = false;
      await wait(Number(q.get("slowsend") ?? 0));
      if (q.get("sendfails")) throw "The server refused the message";
    },
    take_back_message: async () => window.__mock.held && !(window.__mock.held = false),
    pick_attachments: async () => [{ token: "t1", name: "map.png", mime: "image/png", size: 52000 }],
    message_attachments: async () => [],
    save_attachment: async () => "~/Downloads/poster-v2.pdf",
    inline_part: async () => (await wait(60000), new ArrayBuffer(0)),
    daemon_status: async () => daemon(q.get("daemon") ?? "stopped"),
    daemon_set_paused: async ({ paused }) => (window.__emit("daemon://status", daemon(paused ? "paused" : "running")), daemon(paused ? "paused" : "running")),
    daemon_set_enabled: async ({ enabled }) => daemon(enabled ? "running" : "stopped"),
    diagnostics: async () => "Yatagarasu\nLinux",
    test_account: async () => "IMAP and SMTP work",
    save_account: async ({ input }) => ({ id: input.account.id, inKeyring: true }),
    // the browser is open until window.__mock.authorize(), or until the sign-in is cancelled
    // each authorized sign-in has its own number
    oauth_connect: () => new Promise((ok, no) => Object.assign(window.__mock, { authorize: () => ok(++signIns), refuse: no })),
    oauth_discard: nothing,
    oauth_cancel: async () => window.__mock.refuse?.("Sign-in cancelled"),
    delete_account: async ({ id }) => void accounts.splice(accounts.findIndex((a) => a.id === id), 1),
    "plugin:event|listen": async ({ event: name, handler }) => {
      const id = next++;
      (listeners[name] ??= []).push({ id, handler });
      return id;
    },
    "plugin:event|unlisten": async ({ event: name, eventId }) => void (listeners[name] = (listeners[name] ?? []).filter((l) => l.id !== eventId)),
    "plugin:window|set_title": async ({ value }) => void (document.title = value),
    "plugin:window|inner_size": async () => ({ width: innerWidth, height: innerHeight }),
    "plugin:window|scale_factor": async () => 1,
    // only noted: this browser gives the page no zoom of its own
    "plugin:webview|set_webview_zoom": async ({ value }) => void (window.__mock.zoom = value),
    "plugin:app|version": async () => "0.0.0",
  };
  for (const name of ["ai_cancel", "ai_input", "calendar_create", "calendar_update", "export_eml", "export_eml_many", "export_pdf", "mark_folder_read", "open_link", "quit", "remove_attachment", "triage_put"]) command[name] = nothing;

  // ---------- the window Tauri gives the page ----------
  const listeners = {};
  const callbacks = {};
  let next = 1;
  window.__emit = (event, payload) => (listeners[event] ?? []).forEach((l) => callbacks[l.handler]?.({ event, id: l.id, payload }));
  window.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: "main" }, currentWebview: { windowLabel: "main", label: "main" } },
    transformCallback: (f) => ((callbacks[next] = f), next++),
    unregisterCallback: (id) => delete callbacks[id],
    invoke: async (name, args = {}) => {
      if (!name.startsWith("plugin:")) calls.push([name, args]);
      if (!command[name]) throw `mock: no command ${name}`;
      return command[name](args);
    },
    convertFileSrc: (path) => path,
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
  // tauri-plugin-dialog replaces these two, and the app is not allowed to use the native box: a
  // confirm() in the app would be a promise, always true (tests/dialogs.test.ts)
  window.alert = (text) => void window.__TAURI_INTERNALS__.invoke("plugin:dialog|message", { message: String(text) });
  window.confirm = async (text) => "Ok" === (await window.__TAURI_INTERNALS__.invoke("plugin:dialog|message", { message: String(text), buttons: "OkCancel" }));

  window.__mock = { zoom: 1, accounts, box, boxes, config, events: () => events, folders, installed, keys, services, online: q.get("net") !== "0", offline: q.get("offline") ?? "", latency: Number(q.get("latency") ?? 0) };
  window.__errors = [];
  addEventListener("error", (e) => window.__errors.push(e.message));
  addEventListener("unhandledrejection", (e) => window.__errors.push("rejection: " + String(e.reason)));
  addEventListener("securitypolicyviolation", (e) => window.__errors.push(`blocked by the CSP: ${e.violatedDirective} ${e.blockedURI}`));
})();
