<script lang="ts">
  import { onMount, tick, untrack } from "svelte";
  import { getVersion } from "@tauri-apps/api/app";
  import { listen } from "@tauri-apps/api/event";
  import { getMotion, onSystemMotion, setMotion, type Motion } from "#lib/motion.js";
  import { app } from "#lib/state.svelte.js";
  import { api, errorText, type Account, type AiProvider, type AiService, type DaemonStatus, type OAuthSettings, type PresetInfo } from "#lib/api.js";
  import { AiError, providerRisk, streamAi, type AiStream } from "#lib/ai.js";
  import { initials } from "#lib/format.js";
  import { inFront, modal } from "#lib/dialog.js";
  import { press } from "#lib/keys.js";
  import Icon from "./Icon.svelte";
  import ServiceFields from "./ServiceFields.svelte";
  import { ZOOMS } from "#lib/zoom.js";
  import type { Prefs } from "#lib/prefs.js";
  import { t } from "#lib/i18n/index.js";

  const firstRun = !app.accounts.some((a) => a.hasSecret);
  let tab = $state(untrack(() => app.settingsTab));
  app.settingsTab = "account";
  let sheet = $state<HTMLElement>();
  let content = $state<HTMLElement>();
  function show(to: typeof tab) {
    tab = to;
    if (content) content.scrollTop = 0;
  }

  // ---------- account ----------
  const blank = (): Account => ({
    id: `new-${crypto.randomUUID()}`,
    name: "",
    email: "",
    username: "",
    imapHost: "",
    imapPort: 993,
    imapSecurity: "tls",
    smtpHost: "",
    smtpPort: 465,
    smtpSecurity: "tls",
    auth: "password",
    oauth: null,
    signature: "",
  });
  const blankOAuth = (provider = "google"): OAuthSettings => ({
    provider,
    clientId: "",
    clientSecret: null,
    authUrl: "",
    tokenUrl: "",
    scope: "",
  });

  function strip(a: (typeof app.accounts)[number]): Account {
    const { hasSecret: _h, secretFallback: _s, ...rest } = $state.snapshot(a);
    return { ...blank(), ...rest };
  }

  let editingId = $state<string | null>(app.accounts[0]?.id ?? null);
  let account = $state<Account>(app.accounts[0] ? strip(app.accounts[0]) : blank());
  let saved = $derived(app.account(account.id));
  let password = $state("");
  /** App passwords (Google, Apple, Yahoo) are shown in groups of 4 with spaces. */
  const cleanPassword = () => {
    const p = password.trim();
    return /^[a-z]{4}( [a-z]{4}){3}$/i.test(p) ? p.replace(/ /g, "") : p;
  };
  let accountStatus = $state<{ ok: boolean; text: string } | null>(null);
  /** the form as it was opened or saved: tells whether leaving it loses something */
  let opened = $state.raw(untrack(() => JSON.stringify(account)));
  let accountDirty = $derived(JSON.stringify(account) !== opened || !!password);
  let busy = $state(false);
  let oauthState = $state<"idle" | "waiting" | "done">("idle");
  /** while the browser is open, what is being authorized stays as it is */
  const waiting = $derived(oauthState === "waiting");
  /** the account as it was at the last sign-in: the access is for that one only */
  let granted = $state.raw<Account | null>(null);
  /** ticket of that sign-in, kept by the backend until the account is saved */
  let signIn: number | null = null;
  const ticket = () => (account.auth === "oauth2" ? signIn : null);
  const discard = (id: string, signIn: number) => api.oauthDiscard(id, signIn).catch(() => {});
  /** what was authorized and not saved does not outlive the form */
  function leaveSignIn() {
    if (oauthState === "waiting") api.oauthCancel().catch(() => {});
    if (signIn !== null) discard(account.id, signIn);
    signIn = null;
    granted = null;
    oauthState = "idle";
  }
  const access = (a: Account) => JSON.stringify([a.email.trim(), a.username.trim(), a.oauth]);
  const host = (h: string) => h.trim().toLowerCase();
  /** the form is no longer what was authorized (servers still empty at the sign-in can be filled in) */
  const outdated = $derived(
    account.auth === "oauth2" && granted !== null &&
      (access(account) !== access(granted) || (["imapHost", "smtpHost"] as const).some((k) => host(granted![k]) && host(granted![k]) !== host(account[k]))),
  );
  let hint = $state("");

  function edit(id: string | null) {
    leaveSignIn();
    editingId = id;
    const a = id ? app.account(id) : null;
    account = a ? strip(a) : blank();
    opened = JSON.stringify(account);
    password = "";
    prevEmail = account.email;
    accountStatus = null;
    hint = "";
    manual = false;
  }

  const mailPresets: Record<string, Partial<Account> & { hint?: string }> = {
    Gmail: {
      imapHost: "imap.gmail.com", imapPort: 993, imapSecurity: "tls", smtpHost: "smtp.gmail.com", smtpPort: 465, smtpSecurity: "tls",
      get hint() { return t("Use an “app password” or OAuth2 with a Google Cloud Client ID (“Desktop app” type)."); },
    },
    Outlook: {
      imapHost: "outlook.office365.com", imapPort: 993, imapSecurity: "tls", smtpHost: "smtp.office365.com", smtpPort: 587, smtpSecurity: "starttls",
      auth: "oauth2",
      get hint() { return t("Microsoft requires OAuth2: register an app in Entra ID (public client, redirect http://localhost) and paste the Client ID."); },
    },
    iCloud: {
      imapHost: "imap.mail.me.com", imapPort: 993, imapSecurity: "tls", smtpHost: "smtp.mail.me.com", smtpPort: 587, smtpSecurity: "starttls",
      get hint() { return t("An app-specific password is needed: account.apple.com → Sign-In and Security → App-Specific Passwords."); },
    },
    Fastmail: {
      imapHost: "imap.fastmail.com", imapPort: 993, imapSecurity: "tls", smtpHost: "smtp.fastmail.com", smtpPort: 465, smtpSecurity: "tls",
      get hint() { return t("Use a Fastmail app password."); },
    },
  };

  function applyPreset(name: string) {
    const { hint: h, ...p } = mailPresets[name];
    Object.assign(account, p);
    if (account.auth === "oauth2" && !account.oauth) account.oauth = blankOAuth(name === "Outlook" ? "microsoft" : "google");
    if (account.oauth) account.oauth.provider = name === "Outlook" ? "microsoft" : name === "Gmail" ? "google" : account.oauth.provider;
    hint = h ?? "";
  }

  let prevEmail = untrack(() => account.email);
  function onEmail() {
    if (!account.username || account.username === prevEmail) account.username = account.email;
    prevEmail = account.email;
    const domain = account.email.split("@")[1]?.toLowerCase() ?? "";
    if (!account.imapHost) {
      if (/gmail|googlemail/.test(domain)) applyPreset("Gmail");
      else if (/icloud|me\.com|mac\.com/.test(domain)) applyPreset("iCloud");
      else if (/outlook|hotmail|live\./.test(domain)) applyPreset("Outlook");
      else if (/fastmail/.test(domain)) applyPreset("Fastmail");
    }
  }

  // ---------- one-click sign-in (Google, Microsoft) ----------
  type Cloud = "google" | "microsoft";
  const builtin = $derived(app.config?.oauthClients ?? { google: false, microsoft: false });
  const cloudName = (p: Cloud) => (p === "google" ? "Google" : "Microsoft");
  function detectCloud(email: string, imapHost: string): Cloud | null {
    const d = email.split("@")[1]?.toLowerCase() ?? "";
    if (/^(gmail|googlemail)\.com$/.test(d) || imapHost === "imap.gmail.com") return "google";
    if (/^(outlook|hotmail|live|msn)\.[a-z.]+$/.test(d) || /office365\.com$/.test(imapHost)) return "microsoft";
    return null;
  }
  const cloud = $derived(detectCloud(account.email, account.imapHost));
  /** full form instead of the simple flow */
  let manual = $state(false);
  const quick = $derived(!saved && cloud !== null && !manual);
  /** the one-click sign-in says how it goes where its note is: nothing is added, the window stays still */
  const inPlace = $derived(quick && cloud !== null && builtin[cloud]);
  let msClientId = $state("");
  /** Gmail without built-in credentials: the app password is suggested, the Google Cloud registration on request */
  let googleSetup = $state(false);
  let setupBusy = $state(false);

  async function quickSignIn() {
    if (!cloud) return;
    if (!/^[^@\s]+@[^@\s]+\.[^@\s]+$/.test(account.email.trim())) {
      accountStatus = { ok: false, text: t("Enter your email address.") };
      return;
    }
    const p = cloud;
    applyPreset(p === "google" ? "Gmail" : "Outlook");
    hint = "";
    account.email = account.email.trim();
    account.username = account.email;
    account.auth = "oauth2";
    account.oauth = blankOAuth(p);
    if (await oauthLogin(true)) await saveAccount();
  }

  async function importGoogle() {
    setupBusy = true;
    try {
      if (await api.oauthImportGoogle()) {
        await app.reloadConfig();
        app.notify(t("Google credentials imported: signing in is now one click"));
      }
    } catch (e) {
      app.notify(errorText(e), "error");
    } finally {
      setupBusy = false;
    }
  }

  async function saveMicrosoft() {
    setupBusy = true;
    try {
      await api.oauthSetMicrosoft(msClientId);
      await app.reloadConfig();
      app.notify(t("Microsoft application ID saved: signing in is now one click"));
    } catch (e) {
      app.notify(errorText(e), "error");
    } finally {
      setupBusy = false;
    }
  }

  function usePassword() {
    manual = true;
    applyPreset(cloud === "google" ? "Gmail" : "Outlook");
    setAuth("password");
    if (cloud === "google") hint = t("Paste the 16-letter app password in the Password field, then press “Add”.");
  }

  const open = (url: string) => api.openLink(url).catch((e) => app.notify(errorText(e), "error"));

  function setAuth(kind: "password" | "oauth2") {
    account.auth = kind;
    if (kind === "oauth2" && !account.oauth) account.oauth = blankOAuth(/outlook|office365/.test(account.imapHost) ? "microsoft" : "google");
    accountStatus = null;
  }

  /** `saves`: who asks saves the account afterwards, with no “Save” to press */
  async function oauthLogin(saves = false): Promise<boolean> {
    const p = account.oauth?.provider;
    if (!account.oauth?.clientId.trim() && !((p === "google" || p === "microsoft") && builtin[p])) {
      accountStatus = { ok: false, text: t("Enter the OAuth Client ID.") };
      return false;
    }
    const form = account;
    const asked = $state.snapshot(account);
    oauthState = "waiting";
    accountStatus = { ok: true, text: t("Complete the sign-in in the browser…") };
    try {
      const got = await api.oauthConnect(asked);
      if (account !== form || oauthState !== "waiting") {
        discard(asked.id, got); // left meanwhile: the answer is not for this form
        return false;
      }
      signIn = got;
      granted = asked;
      oauthState = "done";
      accountStatus = { ok: true, text: saves ? t("Access authorized.") : saved ? t("Access authorized. Press “Save” to store it.") : t("Access authorized. Press “Add” to store it.") };
      return true;
    } catch (e) {
      if (account !== form || oauthState !== "waiting") return false;
      oauthState = "idle";
      accountStatus = { ok: false, text: errorText(e) };
      return false;
    }
  }

  /** the access just obtained goes neither to another account nor to another server */
  function refused() {
    if (outdated) accountStatus = { ok: false, text: t("The account changed after the sign-in. Sign in again to authorize it.") };
    return outdated;
  }

  async function testAccount() {
    if (refused()) return;
    busy = true;
    accountStatus = null;
    try {
      accountStatus = { ok: true, text: await api.testAccount($state.snapshot(account), cleanPassword() || null, ticket()) };
    } catch (e) {
      accountStatus = { ok: false, text: errorText(e) };
    } finally {
      busy = false;
    }
  }

  async function saveAccount() {
    if (!account.email || !account.imapHost || !account.smtpHost) {
      accountStatus = { ok: false, text: t("Fill in email, IMAP server and SMTP server.") };
      return;
    }
    if (refused()) return;
    busy = true;
    try {
      const r = await api.saveAccount($state.snapshot(account), account.auth === "password" ? cleanPassword() || null : null, ticket());
      await app.reloadConfig();
      app.notify(r.inKeyring ? t("Account saved") : t("Account saved (keyring not available: credentials in the configuration file)"));
      edit(r.id);
      if (firstRun) app.settingsOpen = false;
      await app.refreshAll();
    } catch (e) {
      accountStatus = { ok: false, text: errorText(e) };
    } finally {
      busy = false;
    }
  }

  async function deleteAccount() {
    const gone = saved;
    if (!gone) return;
    const ok = await app.ask({
      title: t("Remove the account {0} from Yatagarasu?", gone.email),
      text: t("The mail on the server is not touched. To use the account here again you have to add it and sign in."),
      ok: t("Remove account"),
      danger: true,
    });
    if (!ok) return;
    try {
      await api.deleteAccount(gone.id);
      await app.reloadConfig();
      edit(app.accounts[0]?.id ?? null);
      await app.forgetAccount(gone.id);
      app.notify(t("Account removed"));
    } catch (e) {
      app.notify(errorText(e), "error");
    }
  }

  // ---------- AI ----------
  let providers = $state<AiProvider[]>(structuredClone($state.snapshot(app.config?.providers ?? [])));
  let defaultProvider = $state<string | null>(app.config?.defaultProvider ?? null);
  let aiStyle = $state(app.config?.aiStyle ?? "");
  interface TestRun {
    running: boolean;
    out: { text: string; err: boolean }[];
    ok?: boolean;
    error?: string;
    stream?: AiStream;
    reply: string;
  }
  let tests = $state<Record<string, TestRun>>({});
  /** keys typed and not saved yet, by provider; "" = forget the stored one */
  let keys = $state<Record<string, string | undefined>>({});
  const typedKeys = () => Object.fromEntries(Object.entries($state.snapshot(keys)).filter((k): k is [string, string] => k[1] !== undefined && providers.some((p) => p.id === k[0])));
  /** what the user can change of a provider */
  const fieldsOf = (p: AiProvider) => [p.id, p.name, p.kind, p.endpoint, p.model, p.command, p.sandbox, p.allow];
  const aiForm = () => JSON.stringify([providers.map(fieldsOf), defaultProvider, aiStyle]);
  const aiSaved = $derived(JSON.stringify([(app.config?.providers ?? []).map(fieldsOf), app.config?.defaultProvider ?? null, app.config?.aiStyle ?? ""]));
  let aiDirty = $derived(aiForm() !== aiSaved || Object.keys(typedKeys()).length > 0);
  const savedOf = (p: AiProvider) => app.config?.providers.find((x) => x.id === p.id);
  /** the stored key goes with the address it was typed for (the backend forgets it otherwise) */
  const keyStored = (p: AiProvider) => !!p.hasKey && savedOf(p)?.endpoint === p.endpoint.trim();
  /** What is known of a provider: nothing until it is saved, since only then the backend looks at it. */
  function statusOf(p: AiProvider) {
    const before = savedOf(p);
    if (!before || keys[p.id] !== undefined || before.endpoint !== p.endpoint || before.model !== p.model || before.command !== p.command || before.sandbox !== p.sandbox || before.allow.join() !== p.allow.join()) return { state: "unsaved" as const, problem: null };
    return app.aiStatus?.find((s) => s.id === p.id) ?? null;
  }
  const STATUS = {
    available: { cls: "good", get label() { return t("Available"); }, get title() { return t("The program is on this computer. “Test” also checks that it answers and that you are signed in."); } },
    incomplete: { cls: "warn", get label() { return t("Incomplete"); }, title: "" },
    unavailable: { cls: "bad", get label() { return t("Not available"); }, title: "" },
    checking: { cls: "", get label() { return t("Checking…"); }, title: "" },
    unsaved: { cls: "", get label() { return t("Not saved yet"); }, title: "" },
  };
  const REASON = {
    get auth() { return t("Key not accepted"); },
    get endpoint() { return t("Wrong address"); },
    get model() { return t("Model not available"); },
    get limit() { return t("Limit reached"); },
  } as Record<string, string | undefined>;
  function badgeOf(p: AiProvider, s: NonNullable<ReturnType<typeof statusOf>>) {
    const known = STATUS[s.state];
    if (p.kind !== "command" && s.state === "available") return { cls: known.cls, label: t("Connected"), title: t("The service answered: address, key and model are right.") };
    return { cls: known.cls, label: ("reason" in s && REASON[s.reason ?? ""]) || known.label, title: known.title || (s.problem ?? "") };
  }
  let addOpen = $state(false);
  const sandboxOk = app.config?.sandboxAvailable ?? false;
  const isLinux = app.config?.platform === "linux";

  let presets = $state<PresetInfo[]>([]);
  let services = $state<AiService[]>([]);
  // installed CLIs are looked up only when the Assistant tab opens
  let presetsAsked = false;
  $effect(() => {
    if (tab !== "ai" || presetsAsked) return;
    presetsAsked = true;
    app.checkAi();
    api.aiPresets().then((p) => (presets = p)).catch(() => {});
    api.aiServices().then((s) => (services = s)).catch((e) => app.notify(errorText(e), "error"));
  });
  const program = (cmd: string) => cmd.trim().split(/\s+/)[0]?.split("/").pop() ?? "";
  /** CLIs found on the computer and not configured yet */
  const detected = $derived(
    presets.filter((pr) => pr.installed && !providers.some((p) => program(p.command) === program(pr.command))),
  );
  const sortedPresets = $derived([...presets].sort((a, b) => Number(b.installed) - Number(a.installed)));

  function addProvider(preset?: { id?: string; name: string; command: string }) {
    const base = preset?.name ?? t("New provider");
    let id = preset?.id ?? (base.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "provider");
    while (providers.some((p) => p.id === id)) id += "-2";
    providers.push({ id, name: base, kind: "command", endpoint: "", model: "", command: preset?.command ?? "", sandbox: true, allow: [] });
    if (!defaultProvider) defaultProvider = id;
    addOpen = false;
  }

  function addService(s: AiService) {
    let id = s.kind;
    // also not one that is being removed: it would get its key
    while ([...providers, ...(app.config?.providers ?? [])].some((p) => p.id === id)) id += "-2";
    providers.push({ id, name: s.name, kind: s.kind, endpoint: "", model: "", command: "", sandbox: true, allow: [] });
    if (!defaultProvider) defaultProvider = id;
    addOpen = false;
  }
  /** enough is filled in to try it */
  function testable(p: AiProvider) {
    if (p.kind === "command") return !!p.command.trim();
    const s = services.find((x) => x.kind === p.kind);
    return !!s && !!p.model.trim() && (!s.customAddress || !!p.endpoint.trim()) && (!s.needsKey || !!keys[p.id] || (keyStored(p) && keys[p.id] !== ""));
  }

  function removeProvider(id: string) {
    providers = providers.filter((p) => p.id !== id);
    delete keys[id];
    if (defaultProvider === id) defaultProvider = providers[0]?.id ?? null;
  }

  /** The backend asks for confirmation with a native dialog for new commands, reduced isolation and new services (AUD-007). */
  async function saveAi(close = true): Promise<boolean> {
    try {
      await api.saveAiSettings($state.snapshot(providers), defaultProvider, aiStyle, typedKeys());
    } catch (e) {
      app.notify(errorText(e) === t("Change cancelled") ? t("Change cancelled: provider not allowed") : errorText(e), "error");
      return false;
    }
    keys = {};
    app.aiStatus = null; // about the settings of before
    await app.reloadConfig();
    // as the backend wrote them, and whether there is a key
    for (const p of providers) {
      const now = savedOf(p);
      if (now && p.kind !== "command") Object.assign(p, { endpoint: now.endpoint, model: now.model, hasKey: now.hasKey, keyFallback: now.keyFallback });
    }
    // a service may take long to answer: it is not waited for
    app.checkAi();
    if (close) {
      app.notify(t("AI settings saved"));
      app.settingsOpen = false;
    }
    return true;
  }

  /**
   * Interactive test: also shows the CLI's messages and lets the user answer,
   * so the sign-in (e.g. Antigravity) happens inside the sandbox.
   */
  async function testProvider(p: AiProvider) {
    if (!(await saveAi(false))) return;
    tests[p.id] = { running: true, out: [], reply: "" };
    const run = tests[p.id];
    const push = (raw: string, err = false) => {
      // the virtual terminal uses \r\n
      const text = raw.replace(/\r\n?/g, "\n");
      const last = run.out.at(-1);
      if (last && last.err === err) last.text += text;
      else run.out.push({ text, err });
    };
    const s = streamAi("", p.id, (chunk, err) => push(chunk, err), true);
    run.stream = s;
    try {
      await s.done;
      run.ok = true;
      if (!run.out.some((o) => !o.err && o.text.trim())) push(t("(no output)"));
    } catch (e) {
      run.ok = false;
      run.error = errorText(e);
      if (p.kind !== "command" && e instanceof AiError && e.detail) push(e.detail, true);
    } finally {
      run.running = false;
      run.stream = undefined;
      if (p.kind !== "command") app.checkAi();
    }
  }

  async function sendReply(run: TestRun) {
    if (!run.stream || !run.reply.trim()) return;
    try {
      await api.aiInput(run.stream.id, run.reply.trim());
      run.out.push({ text: `\n› ${t("answer sent")}\n`, err: true });
      run.reply = "";
    } catch (e) {
      app.notify(errorText(e), "error");
    }
  }

  /** Text with the http(s) links separated, to make them clickable. */
  function linkParts(text: string): { text: string; url: boolean }[] {
    return text.split(/(https?:\/\/[^\s"'<>]+)/g).filter(Boolean).map((part) => ({ text: part, url: /^https?:\/\//.test(part) }));
  }

  // ---------- general ----------
  let notifications = $state(app.config?.notifications ?? true);
  let alerts = $state(app.config?.alerts ?? true);
  let daemon = $state<DaemonStatus | null>(null);
  let daemonBusy = $state(false);
  let daemonAsked = false;
  $effect(() => {
    if (tab !== "general" || daemonAsked) return;
    daemonAsked = true;
    api.daemonStatus().then((s) => (daemon = s)).catch(() => {});
  });
  $effect(() => {
    if (tab !== "general") return;
    let unlisten: (() => void) | undefined;
    let alive = true;
    listen<DaemonStatus>("daemon://status", (e) => (daemon = e.payload)).then((f) => {
      if (alive) unlisten = f;
      else f();
    });
    return () => {
      alive = false;
      unlisten?.();
    };
  });
  async function toggleDaemon(enable: boolean) {
    daemonBusy = true;
    try {
      daemon = await api.daemonSetEnabled(enable);
      app.notify(enable ? t("Background mail daemon enabled") : t("Background mail daemon disabled"));
    } catch (e) {
      app.notify(errorText(e), "error");
    } finally {
      daemonBusy = false;
    }
  }
  async function resumeDaemon() {
    daemonBusy = true;
    try {
      await api.daemonSetPaused(false); // the new state arrives with "daemon://status"
    } catch (e) {
      app.notify(errorText(e), "error");
    } finally {
      daemonBusy = false;
    }
  }
  let version = $state("");
  // applied at once, like the other appearance settings of the system
  let motion = $state<Motion>(getMotion());
  function chooseMotion(m: Motion) {
    setMotion(m);
    motion = getMotion();
  }
  $effect(() => onSystemMotion(() => (motion = getMotion())));
  getVersion().then((v) => (version = v)).catch(() => {});
  let checking = $state(false);
  async function checkNow() {
    checking = true;
    await app.checkUpdates(true);
    checking = false;
    if (!app.update) return;
    // the button pressed is gone: from here the next Tab is on the one that installs
    await tick();
    found?.focus();
  }
  let found = $state<HTMLElement>();
  let copied = $state(false);
  /** diagnostics text, shown before copying it */
  let diag = $state<string | null>(null);
  let diagArea = $state<HTMLTextAreaElement>();
  async function showDiagnostics() {
    try {
      diag = await app.diagnostics();
    } catch (e) {
      app.notify(t("Diagnostics not available: {0}", errorText(e)), "error");
    }
  }
  // the copy starts directly from the click: WebKit refuses it after a wait
  function copyDiagnostics() {
    if (diag === null) return;
    navigator.clipboard.writeText(diag).then(
      () => {
        copied = true;
        setTimeout(() => (copied = false), 2500);
      },
      () => {
        diagArea?.select();
        app.notify(t("Copy failed: the text is selected, press Ctrl+C"), "error");
      },
    );
  }
  /** applied at once, like the rest of this section */
  async function saveNotifications() {
    try {
      await api.savePreferences(notifications, alerts);
      await app.reloadConfig();
    } catch (e) {
      notifications = app.config?.notifications ?? true;
      alerts = app.config?.alerts ?? true;
      app.notify(errorText(e), "error");
    }
  }

  // ---------- leaving ----------
  /** Asks before throwing away what was typed and not saved. */
  async function mayLeave(what: "account" | "all") {
    const lost = [accountDirty && t("Account"), what === "all" && aiDirty && t("Assistant")].filter(Boolean);
    if (!lost.length) return true;
    return app.ask({
      title: t("Discard the changes?"),
      text: t("Not saved yet: {0}.", lost.join(", ")),
      ok: t("Discard"),
      cancel: t("Keep editing"),
      danger: true,
    });
  }
  async function pickAccount(id: string | null) {
    if (id !== editingId && (await mayLeave("account"))) edit(id);
  }
  async function close() {
    if (!firstRun && (await mayLeave("all"))) app.settingsOpen = false;
  }
  function onKey(e: KeyboardEvent) {
    if (e.key !== "Escape" || e.defaultPrevented || !press(e) || !inFront(sheet)) return;
    e.preventDefault();
    close();
  }
  // a sign-in left half way does not go on behind the closed window
  onMount(() => () => leaveSignIn());
</script>

<svelte:window onkeydown={onKey} />

{#snippet choice<K extends keyof Prefs>(key: K, name: string, text: string, options: [Prefs[K], string][])}
  <div class="about">
    <div>
      <b>{name}</b>
      <small>{text}</small>
    </div>
    <div class="segmented small motion" role="group" aria-label={name}>
      {#each options as [value, label] (value)}
        <button class:on={app.prefs[key] === value} aria-pressed={app.prefs[key] === value} onclick={() => app.setPref(key, value)}>{label}</button>
      {/each}
    </div>
  </div>
{/snippet}

<div class="backdrop" role="presentation" onclick={(e) => e.target === e.currentTarget && close()}>
  <div class="sheet" bind:this={sheet} use:modal role="dialog" aria-modal="true" aria-label={t("Settings")}>
    <header>
      <nav class="segmented" aria-label={t("Settings sections")}>
        <button class:on={tab === "account"} aria-current={tab === "account" ? "page" : undefined} onclick={() => show("account")}><Icon name="envelope" size={14} /> {t("Account")}</button>
        <button class:on={tab === "ai"} aria-current={tab === "ai" ? "page" : undefined} onclick={() => show("ai")}><Icon name="sparkles" size={14} /> {t("Assistant")}</button>
        <button class:on={tab === "general"} aria-current={tab === "general" ? "page" : undefined} onclick={() => show("general")}><Icon name="gear" size={14} /> {t("General")}</button>
        <button class:on={tab === "mail"} aria-current={tab === "mail" ? "page" : undefined} onclick={() => show("mail")}><Icon name="inbox" size={14} /> {t("Reading and writing")}</button>
      </nav>
      {#if !firstRun}
        <button class="tb-btn close" aria-label={t("Close")} title={t("Close (Esc)")} onclick={close}><Icon name="close" size={16} /></button>
      {/if}
    </header>

    <div class="content" class:split={tab === "account" && !firstRun} bind:this={content}>
      {#if tab === "account"}
        {#if !firstRun}
          <div class="acc-list">
            {#each app.accounts as a (a.id)}
              <button class="acc" class:on={editingId === a.id} aria-current={editingId === a.id ? "true" : undefined} onclick={() => pickAccount(a.id)}>
                <span class="av" style:background={app.markOf(a.id).color} style:color={app.markOf(a.id).ink}>{initials(a.name || a.email)}</span>
                <span class="acc-txt">
                  <b>{a.name || a.email}</b>
                  <small>{[a.name && a.email, !a.hasSecret && t("credentials missing")].filter(Boolean).join(" · ")}</small>
                </span>
              </button>
            {/each}
            <button class="acc add" class:on={editingId === null} aria-current={editingId === null ? "true" : undefined} onclick={() => pickAccount(null)}>
              <span class="av plus"><Icon name="plus" size={14} /></span>
              <span class="acc-txt"><b>{t("Add account")}</b></span>
            </button>
          </div>
        {/if}

        <div class="acc-form">
          {#if firstRun}
            <div class="welcome">
              <img src="/favicon.png" alt="" />
              <h2>{t("Welcome to Yatagarasu")}</h2>
              <p>{t("Connect your mail account.")}</p>
            </div>
          {/if}
          {#if !saved}
            <div class="presets" role="group" aria-label={t("Mail service")}>
              {#each Object.keys(mailPresets) as name}
                <button class="chip" disabled={waiting} onclick={() => applyPreset(name)}>{name}</button>
              {/each}
            </div>
          {/if}
          {#if hint && !quick}<p class="hint">{hint}</p>{/if}

          <div class="form">
            <label for="f-name">{t("Name")}</label>
            <input id="f-name" class="field" autocomplete="name" bind:value={account.name} placeholder={t("John Smith")} />
            <label for="f-email">Email</label>
            <input id="f-email" class="field" type="email" autocomplete="email" bind:value={account.email} disabled={waiting} oninput={onEmail} placeholder={t("john@example.com")} />
            {#if quick && cloud}
              <span></span>
              <div class="quick">
                {#if builtin[cloud]}
                  <div class="oauth-row">
                    <button class="btn primary big" disabled={busy || waiting} onclick={quickSignIn}>
                      {#if busy || waiting}<div class="spinner"></div>{/if}
                      {t("Sign in with {0}", cloudName(cloud))}
                    </button>
                    {#if waiting}<button class="btn big" onclick={() => api.oauthCancel()}>{t("Cancel")}</button>{/if}
                  </div>
                  <!-- the note keeps its room under what takes its place; only a long error needs more -->
                  <div class="said">
                    <p class="small-note" class:held={accountStatus}>{t("The browser opens: sign in and authorize Yatagarasu. No password is needed here.")}</p>
                    {#if accountStatus}
                      {#key accountStatus}
                        <p class="small-note" class:done={oauthState === "done" && accountStatus.ok} class:bad={!accountStatus.ok} role={accountStatus.ok ? "status" : "alert"}>
                          {#if oauthState === "done" && accountStatus.ok}<Icon name="check" size={13} />{/if}{accountStatus.text}</p>
                      {/key}
                    {/if}
                  </div>
                {:else if cloud === "google" && !googleSetup}
                  <div class="setup">
                    <b>{t("Connect Gmail with an app password")}</b>
                    <ol>
                      <li>{t("Turn on")} <button class="link" onclick={() => open("https://myaccount.google.com/signinoptions/twosv")}>{t("2-Step Verification")}</button> {t("for your Google account, if it is not on yet.")}</li>
                      <li>{t("Open")} <button class="link" onclick={() => open("https://myaccount.google.com/apppasswords")}>{t("App passwords")}</button>{t(", type “Yatagarasu” and press “Create”.")}</li>
                      <li>{t("Copy the 16-letter password that appears and press “Continue”.")}</li>
                    </ol>
                    <p class="small-note">{t("It works only for Yatagarasu and you can revoke it whenever you want from the same page. It also covers the calendar.")}</p>
                    <button class="btn primary" onclick={usePassword}>{t("Continue")}</button>
                  </div>
                {:else}
                  <div class="setup">
                    <b>{t("Sign-in with {0}: to set up only once", cloudName(cloud))}</b>
                    <p>
                      {t("Every mail client is registered with {0}. Register Yatagarasu once (free, about 10 minutes) and then all your {0} accounts connect with one click.", cloudName(cloud))}
                    </p>
                    {#if cloud === "google"}
                      <ol>
                        <li><button class="link" onclick={() => open("https://console.cloud.google.com/projectcreate")}>Google Cloud</button>: {t("create a project, for example “Yatagarasu”.")}</li>
                        <li><button class="link" onclick={() => open("https://console.cloud.google.com/auth/overview")}>Google Auth Platform</button> → {t("“Get started”: app name “Yatagarasu”, your email, audience")} <b>{t("External")}</b>.</li>
                        <li>{t("In “Audience” press")} <b>{t("Publish app")}</b> {t("(status “In production”): in testing mode Google expires the sign-in every 7 days.")}</li>
                        <li><button class="link" onclick={() => open("https://console.cloud.google.com/auth/clients")}>{t("Clients")}</button> → {t("“Create client” → type")} <b>{t("Desktop app")}</b> → {t("Create →")} <b>{t("Download JSON")}</b>.</li>
                        <li>{t("Import the downloaded file here.")}</li>
                      </ol>
                      <p class="small-note">{t("At the first sign-in Google warns that the app is not verified: it is yours, choose “Advanced” → “Go to Yatagarasu”.")}</p>
                      <button class="btn primary" disabled={setupBusy} onclick={importGoogle}>{t("Import Google credentials…")}</button>
                    {:else}
                      <ol>
                        <li><button class="link" onclick={() => open("https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade")}>Microsoft Entra</button> → {t("“App registrations” → “New registration”.")}</li>
                        <li>{t("Supported account types:")} <b>{t("any organizational directory and personal Microsoft accounts")}</b>.</li>
                        <li>{t("Redirect URI:")} <b>{t("Public client/native")}</b>, {t("value")} <code>http://localhost</code>.</li>
                        <li>{t("Copy the")} <b>{t("Application (client) ID")}</b> {t("and paste it here.")}</li>
                      </ol>
                      <div class="reply">
                        <input class="field mono" bind:value={msClientId} aria-label={t("Application (client) ID")} placeholder="00000000-0000-0000-0000-000000000000" spellcheck="false" />
                        <button class="btn primary" disabled={setupBusy || !msClientId.trim()} onclick={saveMicrosoft}>{t("Save")}</button>
                      </div>
                    {/if}
                  </div>
                {/if}
                <div class="alt">
                  {#if cloud === "google" && !builtin.google && !googleSetup}<button class="link" onclick={() => (googleSetup = true)}>{t("Sign in with Google (advanced setup)")}</button> ·{:else if cloud === "google"}<button class="link" disabled={waiting} onclick={usePassword}>{t("Use an app password")}</button> ·{/if}
                  <button class="link" disabled={waiting} onclick={() => (manual = true)}>{t("Manual settings")}</button>
                </div>
              </div>
            {:else}
            <label for="f-user">{t("User")}</label>
            <input id="f-user" class="field" autocomplete="username" bind:value={account.username} disabled={waiting} />

            <span class="lbl" id="f-auth">{t("Sign-in")}</span>
            <div class="segmented small" role="group" aria-labelledby="f-auth">
              <button class:on={account.auth === "password"} aria-pressed={account.auth === "password"} disabled={waiting} onclick={() => setAuth("password")}>{t("Password")}</button>
              <button class:on={account.auth === "oauth2"} aria-pressed={account.auth === "oauth2"} disabled={waiting} onclick={() => setAuth("oauth2")}>OAuth2</button>
            </div>

            {#if account.auth === "password"}
              <label for="f-pass">{t("Password")}</label>
              <input id="f-pass" class="field" type="password" autocomplete="current-password" bind:value={password} placeholder={saved?.hasSecret && saved.auth === "password" ? `•••••••• (${t("unchanged")})` : ""} />
            {:else if account.oauth}
              <label for="f-oprov">Provider</label>
              <select id="f-oprov" class="field" bind:value={account.oauth.provider} disabled={waiting}>
                <option value="google">Google (Gmail, Workspace)</option>
                <option value="microsoft">Microsoft (Outlook, 365)</option>
                <option value="custom">{t("Custom")}</option>
              </select>
              <label for="f-cid">Client ID</label>
              <input
                id="f-cid"
                class="field mono"
                bind:value={account.oauth.clientId}
                disabled={waiting}
                spellcheck="false"
                placeholder={(account.oauth.provider === "google" || account.oauth.provider === "microsoft") && builtin[account.oauth.provider] ? t("built into Yatagarasu (leave empty)") : ""}
              />
              {#if account.oauth.clientId.trim() || account.oauth.provider === "custom" || !builtin[account.oauth.provider as "google" | "microsoft"]}
              <label for="f-csec">Client secret</label>
              <input
                id="f-csec"
                class="field mono"
                value={account.oauth.clientSecret ?? ""}
                disabled={waiting}
                oninput={(e) => (account.oauth!.clientSecret = (e.currentTarget as HTMLInputElement).value || null)}
                placeholder={account.oauth.provider === "google" ? t("required by Google for desktop apps") : t("optional")}
                spellcheck="false"
              />
              {/if}
              {#if account.oauth.provider === "custom"}
                <label for="f-aurl">{t("Authorization")}</label>
                <input id="f-aurl" class="field mono" bind:value={account.oauth.authUrl} disabled={waiting} placeholder="https://…/authorize" />
                <label for="f-turl">Token</label>
                <input id="f-turl" class="field mono" bind:value={account.oauth.tokenUrl} disabled={waiting} placeholder="https://…/token" />
                <label for="f-scope">Scope</label>
                <input id="f-scope" class="field mono" bind:value={account.oauth.scope} disabled={waiting} />
              {/if}
              <span></span>
              <div class="oauth-row">
                {#if oauthState === "waiting"}
                  <button class="btn" onclick={() => api.oauthCancel()}>{t("Cancel sign-in")}</button>
                  <div class="spinner"></div>
                {:else}
                  <button class="btn primary" onclick={() => {
                    manual = true; // an address changed afterwards must not take the form, and its “Save”, away
                    oauthLogin();
                  }}>
                    {oauthState === "done" || (saved?.auth === "oauth2" && saved.hasSecret) ? t("Sign in again") : t("Sign in with the browser")}
                  </button>
                  {#if !outdated && (oauthState === "done" || (saved?.auth === "oauth2" && saved.hasSecret))}<span class="ok-mark"><Icon name="check" size={13} /> {t("authorized")}</span>{/if}
                {/if}
              </div>
              <span></span>
              <p class="small-note">
                {t("The redirect is")} <code>http://127.0.0.1</code> {t("on a random port (RFC 8252). The refresh token goes to the keyring, the access token stays in memory only.")}
              </p>
            {/if}

            <div class="divider">{t("Incoming mail (IMAP)")}</div>
            <label for="f-imap">Server</label>
            <div class="server">
              <input id="f-imap" class="field" bind:value={account.imapHost} disabled={waiting} placeholder={t("imap.example.com")} />
              <input class="field port" type="number" min="1" max="65535" bind:value={account.imapPort} aria-label={t("IMAP port")} />
              <select class="field sec" bind:value={account.imapSecurity} aria-label={t("IMAP security")}>
                <option value="tls">SSL/TLS</option>
                <option value="starttls">STARTTLS</option>
              </select>
            </div>

            <div class="divider">{t("Outgoing mail (SMTP)")}</div>
            <label for="f-smtp">Server</label>
            <div class="server">
              <input id="f-smtp" class="field" bind:value={account.smtpHost} disabled={waiting} placeholder={t("smtp.example.com")} />
              <input class="field port" type="number" min="1" max="65535" bind:value={account.smtpPort} aria-label={t("SMTP port")} />
              <select class="field sec" bind:value={account.smtpSecurity} aria-label={t("SMTP security")}>
                <option value="tls">SSL/TLS</option>
                <option value="starttls">STARTTLS</option>
              </select>
            </div>

            <div class="divider">{t("Signature")}</div>
            <span></span>
            <textarea class="field area" bind:value={account.signature} aria-label={t("Signature")} placeholder={t("John Smith · Example Ltd.")}></textarea>
            {/if}
          </div>

          {#if saved?.secretFallback}
            <div class="status">
              {t("The system keyring is not available: the credentials are saved in the configuration file (readable only by your user). Enable a keyring (KWallet, GNOME Keyring) and save the account again.")}
            </div>
          {/if}
          {#if accountStatus && !inPlace}
            <div class="status" class:ok={accountStatus.ok} role={accountStatus.ok ? "status" : "alert"}>{accountStatus.text}</div>
          {/if}
        </div>
      {:else if tab === "ai"}
        <p class="intro">
          {t("The assistant works with the AI provider you choose: a service with your API key, or a program on this computer. An email goes to it only when you ask for something, and only to the provider you use.")}
        </p>
        <details class="intro">
          <summary>{t("How it works, and what the provider can see")}</summary>
          <p>
            {t("A service receives the text of the emails you use the assistant on, over an encrypted connection, and nothing else. Its key stays in the system keyring and is sent only to the address it was typed for. Every new service must be approved in a system window.")}
          </p>
          <p>
            {t("Yatagarasu works with any AI that has a command line, local or remote. The prompt is sent on stdin, or written to a private file whose path replaces {prompt_file} (or, not recommended, passed in place of {prompt}). The answer is read from stdout. Every new command must be approved in a system window.")}
          </p>
          <p>
            {t("Programs sign in by themselves, with “Test”, and keep their own sign-in: a program such as Claude Code needs no API key here, and its sign-in does not work as one.")}
          </p>
          <p>
            {t("There are no MCP servers to connect, on purpose: the text of an email comes from strangers and could use them. The command for Claude Code turns tools and MCP off; the programs marked “agentic” have tools of their own, so leave isolation on.")}
          </p>
        </details>
        <p class="intro warn-note">
          {t("Email text can contain hostile instructions. With isolation on, the CLI does not see your home folder, the keyring or other apps: only its own configuration and the folders you allow.")}
        </p>
        {#if isLinux && !sandboxOk}
          <p class="intro bad-note">
            {t("bubblewrap is not available: install the bubblewrap package to use isolation, or turn it off for individual providers (not recommended).")}
          </p>
        {/if}

        {#if detected.length}
          <div class="detected">
            <span>{t("Found on this computer:")}</span>
            {#each detected as pr (pr.id)}
              <button class="chip" title={pr.note} onclick={() => addProvider(pr)}><Icon name="plus" size={12} /> {pr.name}</button>
            {/each}
          </div>
        {/if}

        <div class="providers">
          {#if !providers.length}
            <p class="none"><b>{t("The assistant is not set up")}</b> {t("Add a service or a program, test it, then save. With more than one, you choose in the assistant.")}</p>
          {/if}
          {#each providers as p (p.id)}
            {@const service = p.kind === "command" ? null : services.find((s) => s.kind === p.kind)}
            {@const risk = p.kind === "command" ? providerRisk(p.command) : "safe"}
            {@const status = statusOf(p)}
            <div class="provider">
              <input type="radio" name="default" value={p.id} bind:group={defaultProvider} title={t("Default")} aria-label={t("Use {0} by default", p.name)} />
              <div class="pfields">
                <div class="name-row">
                  <input class="field name" bind:value={p.name} aria-label={t("Name")} />
                  {#if status}{@const badge = badgeOf(p, status)}<span class="state {badge.cls}" title={badge.title}><i></i>{badge.label}</span>{/if}
                  {#if risk === "safe"}
                    <span class="risk safe" title={t("No tools: receives text only")}>{t("text only")}</span>
                  {:else if risk === "agentic"}
                    <span class="risk agentic" title={t("Can read files or use tools")}>{t("agentic")}</span>
                  {:else}
                    <span class="risk unknown" title={t("Check that this program has no access to files or tools")}>{t("to check")}</span>
                  {/if}
                  {#if p.kind === "command" && p.sandbox && sandboxOk && isLinux}
                    <span class="risk safe" title={t("Run with bubblewrap: no access to home")}>{t("isolated")}</span>
                  {/if}
                </div>
                {#if service}
                  <ServiceFields {p} {service} stored={keyStored(p)} bind:typed={keys[p.id]} save={() => saveAi(false)} />
                {:else if p.kind === "command"}
                  <div class="cmd">
                    <Icon name="terminal" size={14} />
                    <input class="field mono" bind:value={p.command} aria-label={t("Command")} placeholder={'claude -p --tools ""'} spellcheck="false" />
                  </div>
                {/if}
                {#if status?.problem}<p class="problem {STATUS[status.state].cls}">{status.problem}</p>{/if}
                {#if p.kind === "command"}
                  <label class="check">
                    <input type="checkbox" bind:checked={p.sandbox} />
                    {t("Isolation (bubblewrap)")}{#if !isLinux}<span class="muted"> · {t("available on Linux only")}</span>{/if}
                  </label>
                  {#if p.sandbox}
                    <input
                      class="field mono small-field"
                      value={p.allow.join(", ")}
                      oninput={(e) => (p.allow = (e.currentTarget as HTMLInputElement).value.split(",").map((x) => x.trim()).filter(Boolean))}
                      placeholder={t("Extra allowed folders, e.g. ~/Documents/Templates (optional)")}
                      aria-label={t("Extra allowed folders")}
                      spellcheck="false"
                    />
                  {/if}
                {/if}
                {#if tests[p.id]}
                  {@const run = tests[p.id]}
                  <div class="test" class:ok={run.ok} class:bad={run.ok === false}>
                    {#if run.running}<div class="tstatus"><div class="spinner"></div> {t("Running…")}</div>{/if}
                    {#if run.out.length}
                      <pre class="console">{#each run.out as o}<span class:log={o.err}>{#each linkParts(o.text) as part}{#if part.url}<button class="link" title={t("Open in the browser")} onclick={() => api.openLink(part.text).catch((e) => app.notify(errorText(e), "error"))}>{part.text}</button>{:else}{part.text}{/if}{/each}</span>{/each}</pre>
                    {/if}
                    {#if run.error}<div class="tstatus">{run.error}</div>{:else if run.ok}<div class="tstatus"><Icon name="check" size={13} stroke={2} /> {t("It works")}</div>{/if}
                    {#if run.running && /\{prompt(_file)?\}/.test(p.command)}
                      <div class="reply">
                        <input
                          class="field mono"
                          bind:value={run.reply}
                          placeholder={t("If the CLI asks for a sign-in code, paste it here")}
                          aria-label={t("Answer to the program")}
                          spellcheck="false"
                          onkeydown={(e) => e.key === "Enter" && sendReply(run)}
                        />
                        <button class="btn small" disabled={!run.reply.trim()} onclick={() => sendReply(run)}>{t("Send")}</button>
                      </div>
                    {/if}
                  </div>
                {/if}
              </div>
              <div class="pactions">
                {#if tests[p.id]?.running}
                  <button class="btn small" onclick={() => tests[p.id].stream?.cancel()}>{t("Stop")}</button>
                {:else}
                  <button class="btn small" disabled={!testable(p)} onclick={() => testProvider(p)}>{t("Test")}</button>
                {/if}
                <button class="tb-btn" aria-label={t("Remove {0}", p.name)} title={t("Remove")} onclick={() => removeProvider(p.id)}><Icon name="trash" size={15} /></button>
              </div>
            </div>
          {/each}
        </div>

        <div class="add">
          <button class="btn" aria-expanded={addOpen} onclick={() => (addOpen = !addOpen)}><Icon name="plus" size={14} /> {t("Add provider")}</button>
          {#if addOpen}
            <div class="menu">
              <p>{t("Services, with an API key")}</p>
              {#each services as s (s.kind)}
                <button onclick={() => addService(s)}><b>{s.name}</b><span>{s.note}</span></button>
              {/each}
              <p>{t("Programs on this computer")}</p>
              {#each sortedPresets as pr (pr.id)}
                <button onclick={() => addProvider(pr)}>
                  <b>{pr.name}</b><span>{pr.note}{#if pr.installed}{" · "}<em>{t("installed")}</em>{/if}</span><code>{pr.command}</code>
                </button>
              {/each}
              <button onclick={() => addProvider()}><b>{t("Custom…")}</b><span>{t("Any command")}</span></button>
            </div>
          {/if}
        </div>

        <label class="style-label" for="ai-style">{t("Personal style")} <span>{t("(added to every request)")}</span></label>
        <textarea id="ai-style" class="field area" bind:value={aiStyle} placeholder={t("E.g. Be informal with colleagues, sign as “Alex”, short replies.")}></textarea>
      {:else if tab === "mail"}
        {@render choice("density", t("Message list"), t("Comfortable gives each message two lines, with the beginning of its text."), [["compact", t("Compact")], ["comfortable", t("Comfortable")]])}
        {@render choice("markRead", t("Mark as read"), t("When a message you open stops being new. U changes it by hand at any time."), [["open", t("At once")], ["delay", t("After 2 seconds")], ["never", t("By hand")]])}
        {@render choice("reply", t("Default reply"), t("What Ctrl+R and the bar under a message do. Ctrl+Shift+R does the other."), [["one", t("Reply")], ["all", t("Reply All")]])}
        {@render choice("undoSend", t("Undo send"), t("How long a sent message waits, so that you can take it back. If you close Yatagarasu in the meantime, it leaves at once."), [["0", t("shortcuts|Off")], ["5", t("{0} s", 5)], ["10", t("{0} s", 10)], ["20", t("{0} s", 20)], ["30", t("{0} s", 30)]])}
      {:else}
        <label class="check big">
          <input type="checkbox" bind:checked={notifications} onchange={saveNotifications} />
          <span>
            <b>{t("Notifications for new mail")}</b>
            <small>{t("Yatagarasu stays connected to the Inbox of every account (IMAP IDLE) and shows a system notification with sender and subject.")}</small>
          </span>
        </label>

        <label class="check big">
          <input type="checkbox" bind:checked={alerts} onchange={saveNotifications} />
          <span>
            <b>{t("Notifications for problems")}</b>
            <small>{t("Only for what needs you: a sign-in that your provider refuses, or background mail that stopped.")}</small>
          </span>
        </label>

        <div class="about">
          <div>
            <b class="daemon-title">
              {t("Background mail daemon")}
              {#if daemon && daemon.backend !== "unsupported"}
                <span class="pill" class:on={daemon.running && daemon.state !== "paused" && daemon.state !== "error"}>
                  {#if daemon.running && daemon.state === "paused"}
                    {t("Paused")}
                  {:else if daemon.running && daemon.state === "error"}
                    {t("Not connected")}
                  {:else if daemon.running && daemon.enabled}
                    {daemon.backend === "systemd" ? t("Active · systemd") : t("Active")}
                  {:else if daemon.running}
                    {t("Active (manual)")}
                  {:else if daemon.enabled}
                    {t("Enabled (stopped)")}
                  {:else}
                    {t("Off")}
                  {/if}
                </span>
              {/if}
            </b>
            <small>
              {#if daemon?.backend === "unsupported"}
                {t("Available on Linux only.")}
              {:else}
                {t("Keeps watching for new mail even when Yatagarasu is closed and starts automatically at login, without keeping a window in memory.")}
              {/if}
            </small>
            {#if daemon?.running && daemon.state === "error"}<small class="warn-inline">{daemon.detail}</small>{/if}
            {#if daemon?.running}
              <small>
                {daemon.tray
                  ? t("Its icon is in the system tray: from there you can open the window, check for mail, pause or quit.")
                  : t("This desktop shows no tray icons, so the daemon has none. On GNOME, install the extension “AppIndicator and KStatusNotifierItem Support”.")}
              </small>
            {/if}
            {#if daemon?.enabled && !notifications}
              <small class="warn-inline">{t("Turn on “Notifications for new mail” above to see desktop alerts.")}</small>
            {/if}
          </div>
          {#if daemon?.running && daemon.state === "paused"}
            <button class="btn primary" disabled={daemonBusy} onclick={resumeDaemon}>{t("Resume")}</button>
          {/if}
          {#if daemon && daemon.backend !== "unsupported"}
            <button
              class="btn"
              class:primary={!daemon.enabled}
              disabled={daemonBusy}
              onclick={() => toggleDaemon(!daemon!.enabled)}
            >
              {#if daemonBusy}<div class="spinner"></div>{/if}
              {daemon.enabled ? t("Disable") : t("Enable")}
            </button>
          {/if}
        </div>

        {@render choice("theme", t("Theme"), t("“System” changes with your desktop."), [["system", t("System")], ["light", t("Light")], ["dark", t("Dark")]])}

        <div class="about">
          <div>
            <b>{t("Zoom")}</b>
            <small>{t("Size of text and buttons in the whole app. A small window has less room: make it larger to go further.")}</small>
          </div>
          <div class="segmented small motion" role="group" aria-label={t("Zoom")}>
            <button aria-label={t("Smaller")} title="Ctrl+−" disabled={app.zoomNow <= ZOOMS[0]} onclick={() => app.setZoom(-1)}>−</button>
            <button aria-label={t("{0}%, back to 100%", Math.round(app.zoomNow * 100))} title="Ctrl+0" onclick={() => app.setZoom(0)}>{Math.round(app.zoomNow * 100)}%</button>
            <button aria-label={t("Larger")} title="Ctrl++" onclick={() => app.setZoom(1)}>+</button>
          </div>
        </div>

        <div class="about">
          <div>
            <b>{t("Motion")}</b>
            <small>{t("Animations and transitions. Follows the system until you choose here.")}</small>
          </div>
          <div class="segmented small motion" role="group" aria-label={t("Motion")}>
            <button class:on={motion === "smooth"} aria-pressed={motion === "smooth"} onclick={() => chooseMotion("smooth")}>{t("motion|Smooth")}</button>
            <button class:on={motion === "reduced"} aria-pressed={motion === "reduced"} onclick={() => chooseMotion("reduced")}>{t("motion|Reduced")}</button>
          </div>
        </div>

        <div class="about">
          <div>
            <b>{t("One-letter shortcuts")}</b>
            <small>{t("E archives, U marks as read, J and K move… Turn them off if you dictate with your voice or press them by mistake: those with Ctrl, the arrows and Del stay.")}</small>
          </div>
          <div class="segmented small motion" role="group" aria-label={t("One-letter shortcuts")}>
            <button class:on={app.letters} aria-pressed={app.letters} onclick={() => app.setLetters(true)}>{t("shortcuts|On")}</button>
            <button class:on={!app.letters} aria-pressed={!app.letters} onclick={() => app.setLetters(false)}>{t("shortcuts|Off")}</button>
          </div>
        </div>

        <div class="about senders">
          <div>
            <b>{t("Remote content")}</b>
            <small>{t("Images and other remote content load automatically only for these senders, when your mail provider confirms the message really comes from them. Add one with “Always from this sender” above a message.")}</small>
            {#if app.remoteSenders.length}
              <ul class="sender-list">
                {#each app.remoteSenders as addr (addr)}
                  <li>
                    <span>{addr}</span>
                    <button class="tb-btn" aria-label={t("Remove {0}", addr)} title={t("Remove {0}", addr)} onclick={() => app.setTrustedSender(addr, false)}><Icon name="close" size={12} /></button>
                  </li>
                {/each}
              </ul>
            {:else}
              <small class="muted">{t("No sender yet.")}</small>
            {/if}
          </div>
        </div>
        <div class="about">
          <div>
            <b>Yatagarasu {version}</b>
            {#if app.update}
              <p class="found" tabindex="-1" bind:this={found}>{t("Yatagarasu {0} is available", app.update.version)}</p>
              {#if app.update.notes}<small class="notes">{app.update.notes}</small>{/if}
              {#if app.draft}<small class="warn-inline">{t("First send or save the message you are writing: Yatagarasu restarts.")}</small>{/if}
            {:else}
              <small>{t("Updates are checked automatically at startup and every 6 hours; they are installed only if signed.")}</small>
            {/if}
          </div>
          {#if app.update}
            <button class="btn primary" disabled={app.updating || !!app.draft} onclick={() => app.installUpdate()}>{app.updating ? t("Updating…") : t("Update and restart")}</button>
          {:else}
            <button class="btn" disabled={checking} onclick={checkNow}>{checking ? t("Checking…") : t("Check for updates")}</button>
          {/if}
        </div>
        <div class="about">
          <div>
            <b>{t("Report a problem")}</b>
            <small>{t("Version, system, account servers and recent errors, to copy and paste into a message. It contains no email addresses, passwords or message content: read it before sending it.")}</small>
          </div>
          {#if diag === null}
            <button class="btn" onclick={showDiagnostics}>{t("Show diagnostics")}</button>
          {:else}
            <button class="btn primary" onclick={copyDiagnostics}>{copied ? t("Copied") : t("Copy")}</button>
          {/if}
        </div>
        {#if diag !== null}
          <textarea class="field area diag" readonly bind:this={diagArea} value={diag} aria-label={t("Diagnostics")}></textarea>
        {/if}
      {/if}
    </div>

    <!-- the quick sign-in has its buttons in the page: no empty bar under it -->
    {#if !(tab === "account" && quick && !saved)}
    <footer>
      {#if tab === "account"}
        {#if saved && !firstRun}
          <button class="btn danger" disabled={busy} onclick={deleteAccount}>{t("Remove account")}</button>
          <div class="grow"></div>
        {/if}
        {#if !quick}
          <button class="btn" disabled={busy || waiting} onclick={testAccount}>{#if busy}<div class="spinner"></div>{/if} {t("Verify")}</button>
          <button class="btn primary" disabled={busy || waiting} onclick={saveAccount}>{saved ? t("Save") : t("Add")}</button>
        {/if}
      {:else if tab === "ai"}
        <button class="btn primary" onclick={() => saveAi()}>{t("Save")}</button>
      {:else}
        <span class="small-note grow">{t("Changes here apply at once.")}</span>
        {#if !firstRun}<button class="btn primary" onclick={close}>{t("Done")}</button>{/if}
      {/if}
    </footer>
    {/if}
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: var(--scrim);
    display: grid;
    place-items: center;
    z-index: 60;
  }
  .sheet {
    width: min(780px, calc(100vw - 60px));
    max-height: calc(100vh - 60px);
    background: var(--bg-elevated);
    border-radius: 12px;
    box-shadow: var(--shadow-sheet);
    display: flex;
    flex-direction: column;
    overflow: hidden;
    animation: var(--enter-sheet);
  }
  header {
    position: relative;
    display: flex;
    justify-content: center;
    padding: 14px;
    border-bottom: 0.5px solid var(--separator);
  }
  .close {
    position: absolute;
    right: 10px;
    top: 12px;
  }
  .segmented {
    display: flex;
    padding: 2px;
    border-radius: 8px;
    background: var(--bg-input);
    box-shadow: inset 0 0 0 1px var(--separator);
  }
  .segmented button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 26px;
    padding: 0 16px;
    border-radius: 6px;
    font-weight: 500;
    color: var(--text-2);
  }
  .segmented button:hover:not(.on):not(:disabled) {
    color: var(--text);
  }
  .segmented button.on {
    background: var(--bg-elevated);
    color: var(--text);
    box-shadow: 0 0 0 1px var(--separator);
  }
  .content {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 18px 26px;
  }
  .welcome {
    text-align: center;
    margin-bottom: 14px;
  }
  .welcome img {
    width: 64px;
    height: 64px;
  }
  .welcome h2 {
    margin: 6px 0 2px;
    font-size: 19px;
  }
  .welcome p {
    margin: 0;
    color: var(--text-2);
  }
  .presets {
    display: flex;
    gap: 6px;
    justify-content: center;
    margin-bottom: 8px;
  }
  .chip {
    height: 24px;
    padding: 0 12px;
    border-radius: 8px;
    background: var(--bg-input);
    box-shadow: inset 0 0 0 1px var(--separator-strong);
    font-size: 12px;
    font-weight: 500;
  }
  .chip:hover:not(:disabled) {
    background: color-mix(in srgb, var(--text) 8%, var(--bg-input));
  }
  .acc-form :is(.chip, .link, .field, .segmented button):disabled {
    opacity: 0.5;
  }
  .hint {
    text-align: center;
    font-size: 12px;
    color: var(--text-2);
    margin: 4px 0 8px;
  }
  .form {
    display: grid;
    grid-template-columns: 90px 1fr;
    gap: 8px 12px;
    align-items: center;
    margin-top: 12px;
  }
  .form label {
    text-align: right;
    color: var(--text-2);
  }
  .divider {
    grid-column: 1 / -1;
    font-size: 12px;
    font-weight: 600;
    color: var(--text-2);
    padding: 10px 0 0;
    border-top: 0.5px solid var(--separator);
    margin-top: 6px;
  }
  .server {
    display: flex;
    gap: 6px;
  }
  .port {
    width: 74px;
  }
  .sec {
    width: 120px;
  }
  .status {
    margin-top: 14px;
    padding: 9px 12px;
    border-radius: 8px;
    background: var(--danger-soft);
    color: var(--danger);
    font-size: 12px;
    white-space: pre-wrap;
    user-select: text;
    -webkit-user-select: text;
  }
  .status.ok {
    background: color-mix(in oklch, var(--success) 14%, transparent);
    color: var(--success);
  }
  .intro {
    margin: 0 0 14px;
    color: var(--text-2);
    font-size: 12px;
  }
  .intro summary {
    width: fit-content;
    border-radius: 4px;
    color: var(--accent-text);
    font-weight: 500;
  }
  .intro p {
    margin: 8px 0 0;
  }
  code,
  .mono {
    font-family: var(--font-mono);
    font-size: 12px;
  }
  .warn-note {
    padding: 8px 10px;
    border-radius: 8px;
    background: color-mix(in oklch, var(--warning) 10%, transparent);
    color: var(--text);
  }
  .none {
    margin: 0;
    padding: 14px 16px;
    border-radius: 10px;
    background: var(--bg-selected-muted);
    color: var(--text-2);
  }
  .none b {
    display: block;
    margin-bottom: 3px;
    color: var(--text);
  }
  .state {
    flex-shrink: 0;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    color: var(--text-2);
  }
  .state i {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--text-3);
  }
  .good {
    color: var(--success);
  }
  .warn {
    color: var(--warning);
  }
  .bad {
    color: var(--danger);
  }
  .state.good i,
  .state.warn i,
  .state.bad i {
    background: currentColor;
  }
  .problem {
    margin: 0;
    font-size: 12px;
    overflow-wrap: anywhere;
  }
  .name-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  /* plain words after the state: only the state and a warning carry colour */
  .risk::before {
    content: "·";
    margin-right: 8px;
    color: var(--text-3);
  }
  .risk {
    flex-shrink: 0;
    font-size: 12px;
    font-weight: 500;
  }
  .risk.safe {
    color: var(--text-2);
  }
  .risk.agentic {
    color: var(--warning);
  }
  .risk.unknown {
    color: var(--text-2);
  }
  .providers {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .provider {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    padding: 10px;
    border-radius: 10px;
    background: var(--bg-input);
  }
  .provider input[type="radio"] {
    margin-top: 8px;
    accent-color: var(--accent);
  }
  .pfields {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .pfields .field {
    background: var(--bg-elevated);
  }
  .name {
    font-weight: 600;
  }
  .cmd {
    position: relative;
  }
  .cmd :global(svg) {
    position: absolute;
    left: 9px;
    top: 8px;
    color: var(--text-3);
  }
  .cmd .field {
    padding-left: 30px;
  }
  .test {
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: 12px;
    color: var(--text-2);
  }
  .test .tstatus {
    display: flex;
    align-items: center;
    gap: 6px;
    white-space: pre-wrap;
    font-family: var(--font-mono);
    max-height: 120px;
    overflow: auto;
    user-select: text;
    -webkit-user-select: text;
  }
  .console {
    margin: 0;
    padding: 8px 10px;
    border-radius: 7px;
    background: var(--bg-selected-muted);
    color: var(--text);
    font: 12px/1.45 var(--font-mono);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    max-height: 180px;
    overflow: auto;
    user-select: text;
    -webkit-user-select: text;
  }
  .console .log {
    color: var(--text-2);
  }
  .console .link {
    display: inline;
    padding: 0;
    font: inherit;
    color: var(--accent-text);
    text-decoration: underline;
    text-align: left;
    word-break: break-all;
  }
  .reply {
    display: flex;
    gap: 6px;
  }
  .reply .field {
    flex: 1;
  }
  .detected {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin-bottom: 12px;
    font-size: 12px;
    color: var(--text-2);
  }
  .detected .chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .test.ok {
    color: var(--success);
  }
  .test.bad {
    color: var(--danger);
  }
  .pactions {
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .btn.small {
    height: 26px;
    padding: 0 10px;
  }
  .add {
    margin: 12px 0 18px;
  }
  /* in the page, not over it: the window scrolls and would cut it */
  .menu {
    margin-top: 8px;
    padding: 5px;
    border-radius: 10px;
    box-shadow: inset 0 0 0 1px var(--separator);
    display: flex;
    flex-direction: column;
  }
  .menu p {
    margin: 6px 10px 2px;
    font-size: 12px;
    font-weight: 600;
    color: var(--text-2);
  }
  .menu button {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 0 8px;
    text-align: left;
    padding: 6px 10px;
    border-radius: 6px;
  }
  .menu button span {
    color: var(--text-2);
    font-size: 12px;
  }
  .menu button code {
    grid-column: 1 / -1;
    color: var(--text-2);
    overflow-wrap: anywhere;
  }
  .menu button:hover {
    background: var(--raised-selected);
  }
  .menu button em {
    font-style: normal;
    font-weight: 600;
    color: var(--success);
  }
  .style-label {
    display: block;
    font-weight: 600;
    margin-bottom: 6px;
  }
  .style-label span {
    font-weight: 400;
    color: var(--text-2);
  }
  .area {
    height: 70px;
    padding: 8px 10px;
    resize: vertical;
  }
  footer {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    padding: 12px 18px;
    border-top: 0.5px solid var(--separator);
  }

  .content.split {
    display: grid;
    grid-template-columns: 190px 1fr;
    gap: 18px;
    padding-left: 14px;
  }
  .acc-list {
    display: flex;
    flex-direction: column;
    gap: 2px;
    border-right: 0.5px solid var(--separator);
    padding-right: 12px;
  }
  .acc {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 6px 8px;
    border-radius: 8px;
    text-align: left;
    min-width: 0;
  }
  .acc:hover {
    background: var(--bg-hover);
  }
  .acc.on {
    background: var(--bg-selected-muted);
  }
  .av {
    width: 28px;
    height: 28px;
    flex-shrink: 0;
    border-radius: 50%;
    display: grid;
    place-items: center;
    font-size: 12px;
    font-weight: 600;
  }
  .av.plus {
    background: var(--bg-input);
    color: var(--text-2);
  }
  .acc-txt {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .acc-txt b,
  .acc-txt small {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .acc-txt b {
    font-weight: 600;
    font-size: 12px;
  }
  .acc-txt small {
    color: var(--text-2);
    font-size: 12px;
  }
  .acc-form {
    min-width: 0;
  }
  .lbl {
    text-align: right;
    color: var(--text-2);
  }
  .segmented.small {
    justify-self: start;
  }
  .segmented.small button {
    height: 24px;
    padding: 0 12px;
    font-size: 12px;
  }
  .oauth-row {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .ok-mark {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--success);
    font-size: 12px;
    font-weight: 600;
  }
  .quick {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
    margin-top: 4px;
  }
  .btn.big {
    height: 34px;
    padding: 0 18px;
    font-size: 13px;
  }
  /* the sign-in button keeps a side room for its spinner: the label does not move when it turns */
  .quick .oauth-row .btn.primary {
    position: relative;
    padding: 0 28px;
  }
  .quick .oauth-row .btn.primary .spinner {
    position: absolute;
    inset: 0 auto 0 8px;
    margin: auto 0;
  }
  .said {
    display: grid;
  }
  .said > p {
    grid-area: 1 / 1;
    overflow-wrap: anywhere;
    user-select: text;
    -webkit-user-select: text;
  }
  .said > .held {
    visibility: hidden;
  }
  .said > .done {
    color: var(--success);
    font-weight: 600;
  }
  .said > .bad {
    color: var(--danger);
    white-space: pre-wrap;
  }
  .said :global(svg) {
    margin-right: 4px;
    vertical-align: -2px;
  }
  .setup {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
    padding: 12px 14px;
    border-radius: 10px;
    background: var(--bg-selected-muted);
    font-size: 12px;
    line-height: 1.45;
  }
  .setup p,
  .setup ol {
    margin: 0;
  }
  .setup ol {
    padding-left: 18px;
    display: flex;
    flex-direction: column;
    /* lines of 24 px: two links in two steps are not too close to hit */
    gap: 7px;
  }
  .setup .reply {
    align-self: stretch;
  }
  .link {
    display: inline;
    padding: 0;
    font: inherit;
    color: var(--accent-text);
  }
  .link:hover:not(:disabled) {
    text-decoration: underline;
  }
  .alt {
    font-size: 12px;
    color: var(--text-2);
  }
  .small-note {
    margin: 0;
    font-size: 12px;
    color: var(--text-2);
  }
  .bad-note {
    padding: 8px 10px;
    border-radius: 8px;
    background: var(--danger-soft);
    color: var(--danger);
  }
  .check {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 12px;
    color: var(--text-2);
  }
  .check input {
    accent-color: var(--accent);
  }
  .check.big {
    align-items: flex-start;
    gap: 10px;
    padding: 6px 4px;
  }
  .check.big input {
    margin-top: 3px;
  }
  .check.big span {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .check.big b {
    color: var(--text);
    font-size: 13px;
  }
  .about {
    display: flex;
    align-items: center;
    gap: 14px;
    margin-top: 14px;
    padding: 12px 4px 0;
    border-top: 0.5px solid var(--separator);
  }
  .about:first-child {
    margin-top: 0;
    border-top: 0;
  }
  .about div {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .about b {
    font-size: 13px;
  }
  .about small,
  .check small {
    color: var(--text-2);
    font-size: 12px;
    line-height: 1.4;
  }
  .about .found {
    margin: 0;
    outline: none;
    font-weight: 500;
  }
  .about .notes {
    white-space: pre-line;
    max-height: 7.5em;
    overflow-y: auto;
  }
  .diag {
    width: 100%;
    height: 150px;
    margin-top: 10px;
    font: 12px/1.45 var(--font-mono);
    white-space: pre;
  }
  .sender-list {
    list-style: none;
    margin: 6px 0 0;
    padding: 0;
    max-height: 140px;
    overflow-y: auto;
  }
  .sender-list li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 12px;
    padding: 2px 0;
  }
  .about .motion {
    flex: 0 0 auto;
    flex-direction: row;
    gap: 0;
  }
  .about .btn {
    flex-shrink: 0;
  }
  .daemon-title {
    display: inline-flex;
    align-items: center;
    gap: 7px;
  }
  .pill {
    font-size: 12px;
    font-weight: 500;
    color: var(--text-2);
  }
  .pill.on {
    color: var(--success);
  }
  .warn-inline {
    color: var(--warning);
  }
  .muted {
    color: var(--text-3);
  }
  .small-field {
    height: 26px;
  }
  .grow {
    flex: 1;
  }
</style>
