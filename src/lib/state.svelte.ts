import {
  api,
  errorText,
  msgKey,
  type AttachmentRef,
  type Config,
  type Folder,
  type FullMessage,
  type MessagePage,
  type MessageSummary,
  type PublicAccount,
  type Role,
  type UpdateInfo,
} from "./api";
import { categoryOf, dropLegacyTriage, legacyTriage, triageKeyOf, type Category, type Triage } from "./triage";
import { locale, t, tn } from "./i18n";
import { isColor } from "./colors";
import { parseSidebar, toggleFolded, toggleMini, withScope, SIDEBAR_KEY, type SidebarPrefs } from "./sidebar";

export interface PendingLink {
  url: string;
  host: string;
  warnings: string[];
}

const HOST_RE = /\b((?:[a-z0-9-]+\.)+[a-z]{2,})\b/i;
const bare = (h: string) => h.toLowerCase().replace(/^www\./, "");

export interface Draft {
  account: string;
  to: string;
  cc: string;
  bcc: string;
  subject: string;
  body: string;
  inReplyTo: string | null;
  references: string[];
  context: FullMessage | null;
  attachments: AttachmentRef[];
  /** draft on the server to replace / delete when sending */
  draftUid: number | null;
  draftFolder: string | null;
}

/** What the list shows: a folder of an account or the unified mailbox. */
export type View = { kind: "folder"; account: string; path: string } | { kind: "unified" };

export const roleTitle: Record<string, string> = {
  get inbox() { return t("Inbox"); },
  get sent() { return t("Sent"); },
  get drafts() { return t("Drafts"); },
  get trash() { return t("Trash"); },
  get junk() { return t("Junk"); },
  get archive() { return t("Archive"); },
  get flagged() { return t("Flagged"); },
  get all() { return t("All Mail"); },
};

const PAGE = 60;

/** Folder and account colors saved in localStorage, keeping only valid ones. */
function loadColors(): Record<string, string> {
  try {
    const v = JSON.parse(localStorage.getItem("colors") ?? "{}");
    if (!v || typeof v !== "object") return {};
    return Object.fromEntries(Object.entries(v).filter((e): e is [string, string] => isColor(e[1])));
  } catch {
    return {};
  }
}

/** A list of strings saved in localStorage (empty if missing or invalid). */
function loadList(key: string): string[] {
  try {
    const v = JSON.parse(localStorage.getItem(key) ?? "[]");
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}
const UNIFIED_PAGE = 40;

const byDate = (a: MessageSummary, b: MessageSummary) => (b.date ?? 0) - (a.date ?? 0);

/** Union of two lists (same message only once, even if in several folders), newest first. */
function mergeLists(a: MessageSummary[], b: MessageSummary[]): MessageSummary[] {
  const keys = new Set<string>();
  const ids = new Set<string>();
  const out: MessageSummary[] = [];
  for (const m of [...b, ...a]) {
    const k = msgKey(m);
    if (keys.has(k) || (m.messageId && ids.has(`${m.account}\u0000${m.messageId}`))) continue;
    keys.add(k);
    if (m.messageId) ids.add(`${m.account}\u0000${m.messageId}`);
    out.push(m);
  }
  return out.sort(byDate);
}

/** most messages in one PDF: each one is laid out in the page before printing */
const MAX_PDF = 50;

class AppState {
  config = $state<Config | null>(null);
  /** folders per account */
  folders = $state<Record<string, Folder[]>>({});
  view = $state<View>({ kind: "unified" });
  /** $state.raw: no deep proxies on hundreds of messages; updated by copy */
  messages = $state.raw<MessageSummary[]>([]);
  total = $state(0);
  selected = $state<string | null>(null);
  /** multi-selection (Ctrl/Shift+click, Ctrl+A): message keys; empty or 2+ */
  picked = $state.raw<string[]>([]);
  /** end of the multi-selection that moves with Shift+arrows, kept in view */
  cursor = $state<string | null>(null);
  /** where Shift+click and Shift+arrows extend from */
  private anchor: string | null = null;
  message = $state.raw<FullMessage | null>(null);
  /** other messages of the same conversation */
  thread = $state.raw<MessageSummary[]>([]);
  loadingList = $state(false);
  loadingMessage = $state(false);
  search = $state("");
  /** local results already shown, the server is still searching */
  searchingServer = $state(false);
  draft = $state<Draft | null>(null);
  settingsOpen = $state(false);
  /** command palette (Ctrl+K); "move" opens it on the folder list for the open message (V) */
  paletteOpen = $state(false);
  paletteMode = $state<"all" | "move">("all");

  openPalette(mode: "all" | "move" = "all") {
    this.paletteMode = mode;
    this.paletteOpen = true;
  }
  /** tab shown when Settings opens */
  settingsTab = $state<"account" | "ai" | "general">("account");
  aiOpen = $state(false);
  /** mail or calendar (remembered between launches) */
  mode = $state<"mail" | "calendar">(localStorage.getItem("mode") === "calendar" ? "calendar" : "mail");
  /** icon-only mode and folded accounts, kept between sessions (issue #7) */
  sidebar = $state<SidebarPrefs>(parseSidebar(localStorage.getItem(SIDEBAR_KEY)));
  /** colors chosen by the user: key "account" for an account, "account\0path" for a folder */
  colors = $state<Record<string, string>>(loadColors());
  /** senders whose remote content (images) loads without asking, lowercase */
  remoteSenders = $state<string[]>(loadList("remoteSenders"));
  /** message whose remote content the user loaded by hand (msgKey): also in its PDF */
  remoteLoaded = $state<string | null>(null);
  /** visible texts of the links of the open message (href -> labels) */
  linkLabels = $state.raw(new Map<string, string[]>());
  pendingLink = $state<PendingLink | null>(null);
  toast = $state<{ text: string; kind: "info" | "error" } | null>(null);
  /** new version found by the automatic check */
  update = $state<UpdateInfo | null>(null);
  updating = $state(false);
  /** recent errors, for "Copy diagnostics" (without email addresses) */
  private errorLog: string[] = [];
  /** AI triage: stable key (account + Message-ID) -> category.
   *  Saved in SQLite; in memory only for the messages already shown. */
  triage = $state.raw<Record<string, Triage>>({});
  private triageAsked = new Set<string>();
  /** first page of the Inbox read by `bootstrap`, used once */
  private bootInbox: Record<string, MessagePage> | null = null;
  /** `bootstrap` already read the folder cache: do not ask again */
  private bootChecked = false;
  /** IDLE connected per account (`mail://idle` event) */
  private idleOk: Record<string, boolean> = {};
  triageFilter = $state<string | null>(null);
  private toastTimer: ReturnType<typeof setTimeout> | undefined;
  private listToken = 0;
  /** unified mailbox: progress per account */
  private cursors: Record<string, { offset: number; total: number }> = {};

  get accounts(): PublicAccount[] {
    return this.config?.accounts ?? [];
  }
  private accountsById = $derived(new Map(this.accounts.map((a) => [a.id, a])));
  account(id: string | null | undefined) {
    return (id && this.accountsById.get(id)) || null;
  }
  folderOf(account: string, path: string) {
    return this.folders[account]?.find((f) => f.path === path) ?? null;
  }
  roleFolder(account: string, role: Role) {
    return this.folders[account]?.find((f) => f.role === role) ?? null;
  }
  get currentFolder() {
    return this.view.kind === "folder" ? this.folderOf(this.view.account, this.view.path) : null;
  }
  get viewRole(): Role | null {
    return this.view.kind === "unified" ? "inbox" : (this.currentFolder?.role ?? null);
  }
  get viewTitle() {
    if (this.view.kind === "unified") return t("All Inboxes");
    const f = this.currentFolder;
    return f ? (f.role ? roleTitle[f.role] : f.name) : t("Mail");
  }
  get viewUnread() {
    if (this.view.kind === "unified") return this.unreadInbox;
    return this.currentFolder?.unread ?? 0;
  }
  get unreadInbox() {
    return this.accounts.reduce((n, a) => n + (this.roleFolder(a.id, "inbox")?.unread ?? 0), 0);
  }
  /** "active" account (to compose a new message) */
  get activeAccount() {
    if (this.view.kind === "folder") return this.view.account;
    return this.message?.account ?? this.accounts[0]?.id ?? "";
  }
  get selectedSummary() {
    return this.messages.find((m) => msgKey(m) === this.selected) ?? null;
  }
  /** Replaces a message in the list (copy-on-write, `messages` is raw). */
  private patchMessage(key: string, changes: Partial<MessageSummary>) {
    const i = this.messages.findIndex((x) => msgKey(x) === key);
    if (i < 0) return;
    const next = this.messages.slice();
    next[i] = { ...next[i], ...changes };
    this.messages = next;
  }
  triageKey(m: MessageSummary) {
    return m.messageId ? triageKeyOf(m.account, m.messageId) : null;
  }
  visibleMessages = $derived.by(() => {
    if (!this.triageFilter) return this.messages;
    return this.messages.filter((m) => {
      const k = this.triageKey(m);
      return k && this.triage[k]?.cat === this.triageFilter;
    });
  });

  /** Color of a folder (or of its account, if the folder has none). */
  colorOf(account: string, path?: string): string | null {
    return (path !== undefined ? this.colors[`${account}\u0000${path}`] : undefined) ?? this.colors[account] ?? null;
  }
  private saveSidebar(next: SidebarPrefs) {
    this.sidebar = next;
    localStorage.setItem(SIDEBAR_KEY, JSON.stringify(next));
  }

  /** Sidebar pane shown or hidden, the rail stays (Ctrl+B). */
  toggleSidebar() {
    this.saveSidebar(toggleMini(this.sidebar));
  }

  /** Shows or hides one account's folders; the other accounts stay as they are. */
  toggleAccountFolded(account: string) {
    this.saveSidebar(toggleFolded(this.sidebar, account, this.accounts.map((a) => a.id)));
  }

  /** Account the window is limited to (the letters in the rail); null = all accounts. */
  get scope(): string | null {
    const s = this.sidebar.scope;
    return s && this.accounts.some((a) => a.id === s && a.hasSecret) ? s : null;
  }

  /**
   * Limits the window to one account and opens its Inbox, or goes back to all
   * accounts and the unified Inbox.
   */
  setScope(account: string | null) {
    this.saveSidebar(withScope(this.sidebar, account, this.accounts.map((a) => a.id)));
    if (this.mode !== "mail") return;
    if (account) {
      const inbox = this.roleFolder(account, "inbox") ?? this.folders[account]?.[0];
      if (inbox) this.openView({ kind: "folder", account, path: inbox.path });
    } else if (this.accounts.filter((a) => a.hasSecret).length > 1) {
      this.openView({ kind: "unified" });
    }
  }

  setColor(key: string, color: string | null) {
    const next = { ...this.colors };
    if (color && isColor(color)) next[key] = color.toLowerCase();
    else delete next[key];
    this.colors = next;
    localStorage.setItem("colors", JSON.stringify(next));
  }

  /** "Mark all as read" from the folder menu. */
  async markFolderRead(account: string, path: string) {
    try {
      await api.markFolderRead(account, path);
      const list = this.folders[account];
      if (list) this.folders[account] = list.map((f) => (f.path === path ? { ...f, unread: 0 } : f));
      if (this.messages.some((m) => m.account === account && m.folder === path && !m.seen))
        this.messages = this.messages.map((m) => (m.account === account && m.folder === path && !m.seen ? { ...m, seen: true } : m));
      const f = this.folderOf(account, path);
      this.notify(t("All messages in “{0}” marked as read", f?.role ? roleTitle[f.role] : (f?.name ?? path)));
    } catch (e) {
      this.notify(errorText(e), "error");
    }
  }

  trustsSender(address: string | null | undefined) {
    return !!address && this.remoteSenders.includes(address.toLowerCase());
  }
  /** Remote content of this sender loads automatically from now on (or no longer). */
  setTrustedSender(address: string, on: boolean) {
    const a = address.trim().toLowerCase();
    if (!a) return;
    this.remoteSenders = on ? [...new Set([...this.remoteSenders, a])].sort() : this.remoteSenders.filter((x) => x !== a);
    localStorage.setItem("remoteSenders", JSON.stringify(this.remoteSenders));
  }

  setMode(mode: "mail" | "calendar") {
    this.mode = mode;
    localStorage.setItem("mode", mode);
  }

  notify(text: string, kind: "info" | "error" = "info") {
    if (kind === "error") this.logError(text);
    this.toast = { text, kind };
    clearTimeout(this.toastTimer);
    this.toastTimer = setTimeout(() => (this.toast = null), kind === "error" ? 7000 : 3500);
  }

  logError(text: string) {
    const clean = text.replace(/[\w.+-]+@[\w-]+(\.[\w-]+)+/g, "<email>").replace(/\s+/g, " ").slice(0, 300);
    const at = new Date().toLocaleString("sv").slice(5, 16);
    this.errorLog.push(`${at} ${clean}`);
    if (this.errorLog.length > 40) this.errorLog.shift();
  }

  /** Update check: silent at startup, with an outcome if asked for. */
  async checkUpdates(manual = false) {
    try {
      this.update = await api.updateCheck();
      if (manual && !this.update) this.notify(t("Yatagarasu is up to date"));
    } catch (e) {
      if (manual) this.notify(errorText(e), "error");
      else this.logError(errorText(e));
    }
  }

  /** Downloads, verifies the signature, installs and restarts the app. */
  async installUpdate() {
    if (this.updating) return;
    this.updating = true;
    try {
      await api.updateInstall();
    } catch (e) {
      this.notify(errorText(e), "error");
      this.update = null;
    } finally {
      this.updating = false;
    }
  }

  async diagnostics() {
    const base = await api.diagnostics();
    const errors = this.errorLog.length ? this.errorLog : ["none"];
    return [base, `WebView: ${navigator.userAgent}`, "", "Recent errors:", ...errors].join("\n");
  }

  /** A single call at startup: configuration, folders and first page from the cache. */
  async init() {
    const boot = await api.bootstrap(PAGE, UNIFIED_PAGE);
    this.config = boot.config;
    await this.migrateTriage();
    if (!this.accounts.length || !this.accounts.some((a) => a.hasSecret)) {
      this.settingsOpen = true;
      return;
    }
    for (const [id, list] of Object.entries(boot.folders)) this.folders[id] = list;
    this.bootInbox = boot.inbox;
    this.bootChecked = true;
    if (this.accounts.length === 1) this.view = { kind: "folder", account: this.accounts[0].id, path: "INBOX" };
    await this.refreshAll();
  }

  /** Triage saved by earlier versions (localStorage) → SQLite, once. */
  private async migrateTriage() {
    const old = legacyTriage();
    if (!old) return;
    const entries = Object.entries(old).flatMap(([k, t]) => {
      const [account, messageId] = k.split("\u0000");
      return account && messageId && t?.cat ? [{ account, messageId, cat: t.cat, why: t.why ?? "" }] : [];
    });
    try {
      for (let i = 0; i < entries.length; i += 2000) await api.triagePut(entries.slice(i, i + 2000));
      dropLegacyTriage();
    } catch {
      /* retried at the next startup */
    }
  }

  /** Saved triage of the messages in the list (only those never asked for). */
  private async loadTriageFor(list: MessageSummary[]) {
    const keys = list
      .filter((m) => m.messageId && !this.triageAsked.has(triageKeyOf(m.account, m.messageId)))
      .map((m) => ({ account: m.account, messageId: m.messageId! }));
    if (!keys.length) return;
    keys.forEach((k) => this.triageAsked.add(triageKeyOf(k.account, k.messageId)));
    try {
      const found = await api.triageGet(keys);
      if (!found.length) return;
      const next = { ...this.triage };
      for (const e of found) {
        const cat = categoryOf(e.cat);
        if (cat) next[triageKeyOf(e.account, e.messageId)] = { cat, why: e.why };
      }
      this.triage = next;
    } catch {
      keys.forEach((k) => this.triageAsked.delete(triageKeyOf(k.account, k.messageId)));
    }
  }

  async reloadConfig() {
    this.config = await api.getConfig();
  }

  async refreshFolders(account: string) {
    try {
      this.folders[account] = await api.listFolders(account);
    } catch (e) {
      const a = this.account(account);
      this.notify(`${a?.email ?? account}: ${errorText(e)}`, "error");
    }
  }

  /** Folders from the local cache: instant, before asking the server. */
  private async loadCachedFolders(ids: string[]) {
    await Promise.all(
      ids.map(async (id) => {
        if (this.folders[id]) return;
        try {
          const cached = await api.cachedFolders(id);
          if (cached && !this.folders[id]) this.folders[id] = cached;
        } catch {
          /* no cache: wait for the server */
        }
      }),
    );
  }

  /** Moves the view to something that exists; `true` if it changed. */
  private fixView(ids: string[]): boolean {
    const before = this.view;
    if (ids.length > 1 && this.view.kind === "folder" && !ids.includes(this.view.account)) this.view = { kind: "unified" };
    if (ids.length === 1 && this.view.kind === "unified") this.view = { kind: "folder", account: ids[0], path: "INBOX" };
    if (this.view.kind === "folder") {
      const { account, path } = this.view;
      if (!this.folderOf(account, path)) {
        const fs = this.folders[account] ?? [];
        const p = fs.find((f) => f.role === "inbox")?.path ?? fs[0]?.path;
        if (p) this.view = { kind: "folder", account, path: p };
      }
    }
    const now = this.view;
    if (now.kind !== before.kind) return true;
    return now.kind === "folder" && before.kind === "folder" && (now.account !== before.account || now.path !== before.path);
  }

  /**
   * Like Apple Mail: first shows folders and messages from the local cache
   * (instant), then syncs with the server in the background.
   */
  /** Updates the unread count of a folder (one STATUS, not the whole tree). */
  async refreshUnread(account: string, path: string) {
    try {
      const n = await api.folderUnread(account, path);
      const f = this.folderOf(account, path);
      if (f) f.unread = n;
    } catch {
      /* the next full refresh will fix it */
    }
  }

  async refreshAll() {
    const ids = this.accounts.filter((a) => a.hasSecret).map((a) => a.id);
    for (const k of Object.keys(this.folders)) if (!ids.includes(k)) delete this.folders[k];
    if (!this.bootChecked) await this.loadCachedFolders(ids);
    this.bootChecked = false;
    const cached = ids.length > 0 && ids.every((id) => this.folders[id]);
    let shown: Promise<void> | null = null;
    if (cached) {
      this.fixView(ids);
      shown = this.loadMessages();
    }
    await Promise.all(ids.map((id) => this.refreshFolders(id)));
    const moved = this.fixView(ids);
    if (!shown || moved) await this.loadMessages();
    else await shown;
  }

  /** Changes reported by IMAP IDLE. */
  private changeTimers: Record<string, ReturnType<typeof setTimeout>> = {};
  onServerChange(account: string) {
    clearTimeout(this.changeTimers[account]);
    this.changeTimers[account] = setTimeout(async () => {
      // IDLE watches only the Inbox: its counter is enough, not the whole tree
      const inbox = this.roleFolder(account, "inbox")?.path;
      if (inbox) await this.refreshUnread(account, inbox);
      else await this.refreshFolders(account);
      const showing =
        this.view.kind === "unified" || (this.view.account === account && this.view.path === inbox);
      if (showing && !this.search && !this.loadingList) await this.loadMessages(true);
    }, 800);
  }

  async openView(view: View) {
    const same =
      view.kind === this.view.kind &&
      (view.kind === "unified" || (this.view.kind === "folder" && view.account === this.view.account && view.path === this.view.path));
    if (same && !this.search) return;
    // opening another account's folder (from the palette, a link…) moves the scope there
    const scope = this.scope;
    if (view.kind === "unified" && scope) this.saveSidebar(withScope(this.sidebar, null, []));
    else if (view.kind === "folder" && scope && scope !== view.account) this.saveSidebar(withScope(this.sidebar, view.account, this.accounts.map((a) => a.id)));
    this.view = view;
    this.search = "";
    this.triageFilter = null;
    this.clearPicked();
    this.selected = null;
    this.message = null;
    this.thread = [];
    await this.loadMessages();
  }

  private unifiedAccounts() {
    return this.accounts.filter((a) => a.hasSecret && this.roleFolder(a.id, "inbox"));
  }

  /** The first page of the current view from the local cache, if there is one. */
  private async cachedPage(): Promise<{ messages: MessageSummary[]; total: number } | null> {
    // at startup it already arrived with `bootstrap`
    const boot = this.bootInbox;
    this.bootInbox = null;
    if (boot) {
      if (this.view.kind === "folder") {
        const p = boot[this.view.account];
        if (p?.messages.length && this.roleFolder(this.view.account, "inbox")?.path === this.view.path) return p;
      } else {
        const pages = this.unifiedAccounts().map((a) => boot[a.id]);
        if (pages.length && pages.every((p) => p)) {
          const messages = pages.flatMap((p) => p.messages).sort(byDate);
          if (messages.length) return { messages, total: pages.reduce((n, p) => n + p.total, 0) };
        }
      }
      // `bootstrap` already looked in the cache: no more requests
      if (this.view.kind === "unified" || this.roleFolder(this.view.account, "inbox")?.path === this.view.path) return null;
    }
    try {
      if (this.view.kind === "folder") {
        const page = await api.cachedMessages(this.view.account, this.view.path, 0, PAGE);
        return page && page.messages.length ? page : null;
      }
      const accs = this.unifiedAccounts();
      const pages = await Promise.all(accs.map((a) => api.cachedMessages(a.id, this.roleFolder(a.id, "inbox")!.path, 0, UNIFIED_PAGE)));
      if (!pages.some((p) => p?.messages.length)) return null;
      const messages = pages.flatMap((p) => p?.messages ?? []).sort((a, b) => (b.date ?? 0) - (a.date ?? 0));
      return { messages, total: pages.reduce((n, p) => n + (p?.total ?? 0), 0) };
    } catch {
      return null;
    }
  }

  /** Instant search in the local cache (FTS5 index). */
  private async localSearch(q: string): Promise<MessageSummary[]> {
    try {
      if (this.view.kind === "folder") return (await api.searchLocal(this.view.account, this.view.path, q)).messages;
      const pages = await Promise.all(
        this.unifiedAccounts().map((a) => api.searchLocal(a.id, this.roleFolder(a.id, "inbox")!.path, q)),
      );
      return pages.flatMap((p) => p.messages).sort(byDate);
    } catch {
      return [];
    }
  }

  /**
   * `soft`: background refresh, without losing the selection. Otherwise it
   * shows the cache immediately (if any) and then syncs with the server on the
   * background connection, so clicks do not wait. A search shows the local
   * results immediately and then adds the server's (which also searches the
   * text and messages never downloaded).
   */
  async loadMessages(soft = false) {
    const token = ++this.listToken;
    const q = this.search.trim();
    let fromCache = false;
    if (q) {
      const local = await this.localSearch(q);
      if (token !== this.listToken) return;
      this.messages = local;
      this.total = local.length;
      fromCache = local.length > 0;
      this.loadTriageFor(local);
    } else if (!soft) {
      const cached = await this.cachedPage();
      if (token !== this.listToken) return;
      if (cached) {
        this.messages = cached.messages;
        this.total = cached.total;
        fromCache = true;
        this.loadTriageFor(cached.messages);
      }
    }
    if (fromCache) soft = true;
    this.loadingList = !soft;
    this.searchingServer = !!q;
    try {
      let messages: MessageSummary[];
      let total: number;
      if (this.view.kind === "folder") {
        const { account, path } = this.view;
        const page = q ? await api.searchMessages(account, path, q) : await api.listMessages(account, path, 0, PAGE, soft);
        messages = page.messages;
        total = page.total;
      } else {
        const accs = this.unifiedAccounts();
        const pages = await Promise.allSettled(
          accs.map((a) => {
            const inbox = this.roleFolder(a.id, "inbox")!.path;
            return q ? api.searchMessages(a.id, inbox, q) : api.listMessages(a.id, inbox, 0, UNIFIED_PAGE, soft);
          }),
        );
        messages = [];
        total = 0;
        this.cursors = {};
        pages.forEach((p, i) => {
          if (p.status === "fulfilled") {
            messages.push(...p.value.messages);
            total += p.value.total;
            this.cursors[accs[i].id] = { offset: p.value.messages.length, total: p.value.total };
          } else this.notify(`${accs[i].email}: ${errorText(p.reason)}`, "error");
        });
        messages.sort(byDate);
      }
      if (token !== this.listToken) return;
      if (q) {
        messages = mergeLists(this.messages, messages);
        total = messages.length;
      }
      this.messages = messages;
      this.total = total;
      this.loadTriageFor(messages);
    } catch (e) {
      if (token === this.listToken) this.notify(q && fromCache ? t("Server search failed: {0}", errorText(e)) : errorText(e), "error");
    } finally {
      if (token === this.listToken) {
        this.loadingList = false;
        this.searchingServer = false;
      }
    }
  }

  async loadMore() {
    if (this.search || this.loadingList || this.messages.length >= this.total) return;
    this.loadingList = true;
    const token = this.listToken;
    try {
      let more: MessageSummary[] = [];
      if (this.view.kind === "folder") {
        const page = await api.listMessages(this.view.account, this.view.path, this.messages.length, PAGE);
        more = page.messages;
      } else {
        const accs = this.unifiedAccounts().filter((a) => {
          const c = this.cursors[a.id];
          return c && c.offset < c.total;
        });
        const pages = await Promise.allSettled(
          accs.map((a) => api.listMessages(a.id, this.roleFolder(a.id, "inbox")!.path, this.cursors[a.id].offset, UNIFIED_PAGE)),
        );
        pages.forEach((p, i) => {
          if (p.status === "fulfilled") {
            more.push(...p.value.messages);
            this.cursors[accs[i].id].offset += p.value.messages.length;
          }
        });
      }
      if (token !== this.listToken) return;
      const known = new Set(this.messages.map(msgKey));
      const merged = [...this.messages, ...more.filter((m) => !known.has(msgKey(m)))];
      if (this.view.kind === "unified") merged.sort(byDate);
      this.messages = merged;
      this.loadTriageFor(more);
    } catch (e) {
      this.notify(errorText(e), "error");
    } finally {
      this.loadingList = false;
    }
  }

  async select(m: { account: string; folder: string; uid: number }) {
    const key = msgKey(m);
    this.selected = key;
    this.loadingMessage = true;
    this.thread = [];
    try {
      const msg = await api.getMessage(m.account, m.folder, m.uid);
      if (this.selected !== key) return;
      this.message = msg;
      const s = this.messages.find((x) => msgKey(x) === key);
      if (s && !s.seen) {
        this.patchMessage(key, { seen: true });
        const f = this.folderOf(m.account, m.folder);
        if (f && f.unread > 0) f.unread--;
      }
      this.loadThread(msg);
    } catch (e) {
      this.notify(errorText(e), "error");
    } finally {
      if (this.selected === key) this.loadingMessage = false;
    }
  }

  /**
   * Conversation: immediately from the local cache (all synced folders), then
   * from the server only if the message replies to something. An isolated
   * message (newsletter, notification) costs no server search: its possible
   * replies are already cached.
   */
  private async loadThread(msg: FullMessage) {
    const refs = [...msg.references, ...(msg.inReplyTo ? [msg.inReplyTo] : [])];
    const ids = [...refs, ...(msg.messageId ? [msg.messageId] : [])];
    if (!ids.length) return;
    const me = msgKey(msg);
    const apply = (list: MessageSummary[]) => {
      if (!this.message || msgKey(this.message) !== me) return false;
      this.thread = list.filter((x) => msgKey(x) !== me && !(msg.messageId && x.messageId === msg.messageId));
      return true;
    };
    try {
      if (!apply(await api.cachedThread(msg.account, ids))) return;
    } catch {
      /* cache not available: ask the server */
    }
    if (!refs.length) return;
    try {
      const list = await api.threadMessages(msg.account, msg.folder, msg.uid, ids);
      apply(mergeLists(this.thread, list));
    } catch {
      /* conversation not available: no problem */
    }
  }

  selectRelative(delta: number) {
    const list = this.visibleMessages;
    if (!list.length) return;
    const i = list.findIndex((m) => msgKey(m) === this.selected);
    const next = list[Math.max(0, Math.min(list.length - 1, i + delta))];
    if (next && msgKey(next) !== this.selected) this.select(next);
  }

  // ---------- multi-selection ----------

  pickedSet = $derived(new Set(this.picked));
  /** selected messages still in the visible list, in list order */
  pickedMessages = $derived.by(() => (this.picked.length ? this.visibleMessages.filter((m) => this.pickedSet.has(msgKey(m))) : []));
  /** two or more messages selected: actions apply to all of them */
  get multi() {
    return this.pickedMessages.length > 1;
  }

  clearPicked() {
    this.picked = [];
    this.cursor = null;
    this.anchor = null;
  }

  private setPicked(keys: string[], cursor: string) {
    this.cursor = cursor;
    if (keys.length > 1) {
      this.picked = keys;
      return;
    }
    // back to a single message: it opens as with a normal click
    this.picked = [];
    const m = keys[0] && this.visibleMessages.find((x) => msgKey(x) === keys[0]);
    if (m && msgKey(m) !== this.selected) this.select(m);
  }

  /** Ctrl+click: adds or removes one message (the open one is the first). */
  pickToggle(m: MessageSummary) {
    const key = msgKey(m);
    const base = this.picked.length ? this.picked : this.selected ? [this.selected] : [];
    const next = base.includes(key) ? base.filter((k) => k !== key) : [...base, key];
    this.anchor = key;
    this.setPicked(next, key);
  }

  /** Shift+click: everything between the anchor and this message. */
  pickRange(m: MessageSummary) {
    const list = this.visibleMessages;
    const from = list.findIndex((x) => msgKey(x) === (this.anchor ?? this.selected));
    const to = list.findIndex((x) => msgKey(x) === msgKey(m));
    if (to < 0) return;
    if (from < 0) return this.pickToggle(m);
    this.anchor = msgKey(list[from]);
    const [a, b] = from < to ? [from, to] : [to, from];
    this.setPicked(list.slice(a, b + 1).map(msgKey), msgKey(m));
  }

  /** Shift+arrow: extends the selection by one message. */
  pickStep(delta: number) {
    const list = this.visibleMessages;
    const at = list.findIndex((x) => msgKey(x) === (this.cursor ?? this.selected));
    if (at < 0) return;
    const next = list[Math.max(0, Math.min(list.length - 1, at + delta))];
    if (next) this.pickRange(next);
  }

  /** Ctrl+A: every message loaded in the list. */
  pickAll() {
    const list = this.visibleMessages;
    if (list.length < 2) return;
    this.anchor = this.selected ?? msgKey(list[0]);
    this.setPicked(list.map(msgKey), msgKey(list[list.length - 1]));
  }

  /** selected messages grouped by account and folder: one IMAP command each */
  private groups(list: MessageSummary[]) {
    const out = new Map<string, { account: string; folder: string; items: MessageSummary[] }>();
    for (const m of list) {
      const k = `${m.account}\u0000${m.folder}`;
      const g = out.get(k) ?? { account: m.account, folder: m.folder, items: [] };
      g.items.push(m);
      out.set(k, g);
    }
    return [...out.values()];
  }

  /** Read/unread or flag on the whole selection. */
  async pickedFlag(flag: "seen" | "flagged", on: boolean) {
    const list = this.pickedMessages.filter((m) => m[flag] !== on);
    if (!list.length) return;
    const apply = (items: MessageSummary[], value: boolean) => {
      const keys = new Set(items.map(msgKey));
      this.messages = this.messages.map((m) => (keys.has(msgKey(m)) ? { ...m, [flag]: value } : m));
      if (flag === "flagged" && this.message && keys.has(msgKey(this.message))) this.message = { ...this.message, flagged: value };
      if (flag === "seen")
        for (const m of items) {
          const f = this.folderOf(m.account, m.folder);
          if (f) f.unread = Math.max(0, f.unread + (value ? -1 : 1));
        }
    };
    apply(list, on);
    const groups = this.groups(list);
    const res = await Promise.allSettled(groups.map((g) => api.setFlags(g.account, g.folder, g.items.map((m) => m.uid), flag, on)));
    const failed = res.flatMap((r, i) => (r.status === "rejected" ? [{ g: groups[i], e: r.reason }] : []));
    for (const { g } of failed) apply(g.items, !on);
    if (failed.length) return this.notify(errorText(failed[0].e), "error");
    const n = list.length;
    this.notify(
      flag === "seen"
        ? on
          ? tn("{0} message marked as read", "{0} messages marked as read", n)
          : tn("{0} message marked as unread", "{0} messages marked as unread", n)
        : on
          ? tn("{0} message flagged", "{0} messages flagged", n)
          : tn("{0} message unflagged", "{0} messages unflagged", n),
    );
  }

  /** Archive, Trash or Junk for the whole selection (each account its own folder). */
  async pickedMoveTo(role: "trash" | "archive" | "junk") {
    const list = this.pickedMessages;
    const targets = new Map<string, string>();
    for (const account of new Set(list.map((m) => m.account))) {
      const target = await this.roleTarget(account, role);
      if (!target) return;
      targets.set(account, target);
    }
    const n = list.length;
    await this.moveMany(
      list,
      (m) => targets.get(m.account)!,
      role === "trash"
        ? tn("{0} message moved to Trash", "{0} messages moved to Trash", n)
        : role === "archive"
          ? tn("{0} message archived", "{0} messages archived", n)
          : tn("{0} message moved to Spam", "{0} messages moved to Spam", n),
    );
  }

  /** "Move to" for the whole selection: only within one account. */
  async pickedMoveToFolder(account: string, target: string) {
    const list = this.pickedMessages.filter((m) => m.account === account);
    const n = list.length;
    await this.moveMany(list, () => target, tn("{0} message moved to “{1}”", "{0} messages moved to “{1}”", n, this.folderOf(account, target)?.name ?? target));
  }

  private async moveMany(list: MessageSummary[], targetOf: (m: MessageSummary) => string, done: string) {
    const moving = list.filter((m) => targetOf(m) !== m.folder);
    if (!moving.length) return;
    const keys = new Set(moving.map(msgKey));
    const first = this.visibleMessages.findIndex((m) => keys.has(msgKey(m)));
    this.messages = this.messages.filter((m) => !keys.has(msgKey(m)));
    this.total = Math.max(0, this.total - moving.length);
    this.clearPicked();
    if (!this.selected || keys.has(this.selected)) {
      this.message = null;
      this.selected = null;
      this.thread = [];
      const list = this.visibleMessages;
      const next = list[Math.min(Math.max(first, 0), list.length - 1)];
      if (next) this.select(next);
    }
    const groups = this.groups(moving);
    const res = await Promise.allSettled(
      groups.map((g) => api.moveMessages(g.account, g.folder, g.items.map((m) => m.uid), targetOf(g.items[0]))),
    );
    const failed = res.flatMap((r, i) => (r.status === "rejected" ? [{ g: groups[i], e: r.reason }] : []));
    if (failed.length) {
      // the messages that did not move go back to their place
      const back = failed.flatMap(({ g }) => g.items);
      this.messages = [...this.messages, ...back].sort(byDate);
      this.total += back.length;
      return this.notify(errorText(failed[0].e), "error");
    }
    this.notify(done);
  }

  // ---------- export ----------

  /** The original message as .eml, in a file chosen by the user. */
  async exportEml(m: { account: string; folder: string; uid: number }) {
    try {
      const path = await api.exportEml(m.account, m.folder, m.uid);
      if (path) this.notify(t("Saved in {0}", path));
    } catch (e) {
      this.notify(errorText(e), "error");
    }
  }

  /** One PDF with these messages (one per page or more), without marking them as read. */
  async exportPdf(list: { account: string; folder: string; uid: number }[]) {
    if (!list.length) return;
    if (list.length > MAX_PDF) return this.notify(t("At most {0} messages in one PDF", MAX_PDF), "error");
    try {
      const open = this.message;
      const full = await Promise.all(list.map((m) => (open && msgKey(open) === msgKey(m) ? open : api.getMessage(m.account, m.folder, m.uid, true))));
      const first = full[0];
      const day = first.date ? new Date(first.date * 1000).toLocaleDateString("sv") + " " : "";
      const name = full.length === 1 ? `${day}${first.subject || t("message")}` : `${this.viewTitle} – ${tn("{0} message", "{0} messages", full.length)}`;
      const { printToPdf } = await import("./print");
      const path = await printToPdf(full, name);
      if (path) this.notify(t("Saved in {0}", path));
    } catch (e) {
      this.notify(errorText(e), "error");
    }
  }

  /** The selected messages as .eml files in a folder chosen by the user. */
  async pickedExportEml() {
    try {
      const done = await api.exportEmlMany(this.pickedMessages);
      if (done) this.notify(tn("{0} message saved in {1}", "{0} messages saved in {1}", done[1], done[0]));
    } catch (e) {
      this.notify(errorText(e), "error");
    }
  }

  private summary(m: { account: string; folder: string; uid: number }) {
    return this.messages.find((x) => msgKey(x) === msgKey(m));
  }

  async toggleFlag(m: { account: string; folder: string; uid: number }) {
    const s = this.summary(m);
    const isOpen = this.message && msgKey(this.message) === msgKey(m);
    const on = !(s?.flagged ?? (isOpen ? this.message!.flagged : false));
    const key = msgKey(m);
    if (s) this.patchMessage(key, { flagged: on });
    if (isOpen) this.message = { ...this.message!, flagged: on };
    try {
      await api.setFlag(m.account, m.folder, m.uid, "flagged", on);
    } catch (e) {
      if (s) this.patchMessage(key, { flagged: !on });
      if (isOpen && this.message && msgKey(this.message) === key) this.message = { ...this.message, flagged: !on };
      this.notify(errorText(e), "error");
    }
  }

  async toggleSeen(m: { account: string; folder: string; uid: number }) {
    const s = this.summary(m);
    if (!s) return;
    const seen = !s.seen;
    this.patchMessage(msgKey(m), { seen });
    const f = this.folderOf(m.account, m.folder);
    if (f) f.unread = Math.max(0, f.unread + (seen ? -1 : 1));
    try {
      await api.setFlag(m.account, m.folder, m.uid, "seen", seen);
    } catch (e) {
      this.notify(errorText(e), "error");
    }
  }

  async moveTo(m: { account: string; folder: string; uid: number }, role: "trash" | "archive" | "junk") {
    const target = await this.roleTarget(m.account, role);
    if (target) await this.moveToFolder(m, target, role === "trash" ? t("Moved to Trash") : role === "archive" ? t("Archived") : t("Moved to Spam"));
  }

  /** Path of the account's Trash/Archive/Junk folder (null after telling why). */
  private async roleTarget(account: string, role: "trash" | "archive" | "junk"): Promise<string | null> {
    // Gmail has no \Archive: archiving means moving to "All Mail" (\All),
    // which removes the Inbox label.
    const pick = () => (this.roleFolder(account, role) ?? (role === "archive" ? this.roleFolder(account, "all") : null))?.path;
    let target = pick();
    if (!target && role === "archive") {
      // no Archive folder on the server: create it (like Thunderbird/Apple Mail)
      try {
        this.folders[account] = await api.ensureArchive(account);
      } catch (e) {
        this.notify(errorText(e), "error");
        return null;
      }
      target = pick();
    }
    if (!target) this.notify(t("No “{0}” folder on the server", roleTitle[role]), "error");
    return target ?? null;
  }

  /** Moves to any folder of the same account ("Move to" menu). */
  async moveToFolder(m: { account: string; folder: string; uid: number }, target: string, done?: string) {
    if (target === m.folder) return;
    const key = msgKey(m);
    const idx = this.messages.findIndex((x) => msgKey(x) === key);
    const removed = this.messages[idx];
    this.messages = this.messages.filter((x) => msgKey(x) !== key);
    this.total = Math.max(0, this.total - 1);
    if (this.selected === key) {
      const list = this.visibleMessages;
      const next = list[Math.min(Math.max(idx, 0), list.length - 1)];
      this.message = null;
      this.selected = null;
      this.thread = [];
      if (next) this.select(next);
    }
    try {
      await api.moveMessage(m.account, m.folder, m.uid, target);
      this.notify(done ?? t("Moved to “{0}”", this.folderOf(m.account, target)?.name ?? target));
    } catch (e) {
      if (removed) this.messages = [...this.messages.slice(0, idx), removed, ...this.messages.slice(idx)];
      this.notify(errorText(e), "error");
    }
  }

  setTriage(entries: Record<string, Triage>) {
    this.triage = { ...this.triage, ...entries };
    const list = Object.entries(entries).map(([k, t]) => {
      const [account, messageId] = k.split("\u0000");
      return { account, messageId, cat: t.cat, why: t.why };
    });
    api.triagePut(list).catch((e) => this.notify(t("Triage not saved: {0}", errorText(e)), "error"));
  }

  onIdleHealth(account: string, ok: boolean) {
    this.idleOk[account] = ok;
  }

  /**
   * Periodic safety check. With IDLE connected on every account the Inbox is
   * already updated in real time: the folder counters are enough (one
   * LIST-STATUS), and the list only if it shows another folder.
   */
  async periodicRefresh() {
    const ids = this.accounts.filter((a) => a.hasSecret).map((a) => a.id);
    if (!ids.length) return;
    if (!ids.every((id) => this.idleOk[id])) return this.refreshAll();
    await Promise.all(ids.map((id) => this.refreshFolders(id)));
    const inboxView = this.view.kind === "unified" || this.roleFolder(this.view.account, "inbox")?.path === this.view.path;
    if (!inboxView && !this.search && !this.loadingList) await this.loadMessages(true);
  }

  /**
   * Every link goes through here: mailto opens the composer, http(s) asks for confirmation (AUD-004).
   * `labels`: visible link texts (href → labels) for the anti-phishing warning;
   * by default those of the open message.
   */
  requestOpenLink(raw: string, labels: Map<string, string[]> = this.linkLabels) {
    let url: URL;
    try {
      url = new URL(raw);
    } catch {
      return;
    }
    if (url.protocol === "mailto:") {
      const p = url.searchParams;
      this.compose({
        account: this.message?.account ?? this.activeAccount,
        to: decodeURIComponent(url.pathname),
        cc: p.get("cc") ?? "",
        subject: p.get("subject") ?? "",
        body: p.get("body") ?? "",
      });
      return;
    }
    if (url.protocol !== "https:" && url.protocol !== "http:") return;
    const warnings: string[] = [];
    const host = url.hostname;
    const shown = [...labels]
      .filter(([href]) => {
        try {
          return new URL(href).href === url.href;
        } catch {
          return false;
        }
      })
      .flatMap(([, l]) => l);
    for (const label of shown) {
      const claimed = label.match(HOST_RE)?.[1];
      if (claimed && bare(claimed) !== bare(host) && !bare(host).endsWith("." + bare(claimed))) {
        warnings.push(t("The link text shows “{0}”, but it leads to “{1}”.", claimed, host));
        break;
      }
    }
    if (host.split(".").some((part) => part.startsWith("xn--")))
      warnings.push(t("The domain uses international characters (possible imitation of a well-known site)."));
    if (/^\d{1,3}(\.\d{1,3}){3}$/.test(host) || host.startsWith("["))
      warnings.push(t("The link points to an IP address instead of a domain."));
    if (url.protocol === "http:") warnings.push(t("The connection is not encrypted (http)."));
    if (url.username || url.password) warnings.push(t("The address contains credentials hidden before the domain."));
    this.pendingLink = { url: url.href, host, warnings };
  }

  private signature(account: string) {
    const sig = this.account(account)?.signature?.trim();
    return sig ? `\n\n-- \n${sig}` : "";
  }

  compose(partial: Partial<Draft> = {}) {
    const account = partial.account || this.activeAccount;
    this.draft = {
      account,
      to: "",
      cc: "",
      bcc: "",
      subject: "",
      body: partial.body === undefined ? this.signature(account) : "",
      inReplyTo: null,
      references: [],
      context: null,
      attachments: [],
      draftUid: null,
      draftFolder: null,
      ...partial,
    };
  }

  /** Adds attachments to the open composer (or opens a new one). */
  attach(refs: AttachmentRef[]) {
    if (!this.draft) this.compose();
    this.draft!.attachments.push(...refs);
  }

  private quote(m: FullMessage) {
    const date = m.date ? new Date(m.date * 1000).toLocaleString(locale) : "";
    const who = m.from ? (m.from.name ? `${m.from.name} <${m.from.address}>` : m.from.address) : "";
    const text = (m.text || "").trim();
    return `\n\n\n${t("On {0}, {1} wrote:", date, who)}\n${text
      .split("\n")
      .map((l) => "> " + l)
      .join("\n")}`;
  }

  /** Whole message (needed to reply/forward from the list menu). */
  async fullMessage(m: { account: string; folder: string; uid: number }): Promise<FullMessage | null> {
    if (this.message && msgKey(this.message) === msgKey(m)) return this.message;
    try {
      return await api.getMessage(m.account, m.folder, m.uid);
    } catch (e) {
      this.notify(errorText(e), "error");
      return null;
    }
  }

  reply(m: FullMessage, all = false) {
    const me = this.account(m.account)?.email.toLowerCase();
    const primary = m.replyTo.length ? m.replyTo : m.from ? [m.from] : [];
    const to = primary.map((c) => c.address);
    const cc = all
      ? [...m.to, ...m.cc].map((c) => c.address).filter((a) => a.toLowerCase() !== me && !to.includes(a))
      : [];
    const subject = /^re:/i.test(m.subject) ? m.subject : `Re: ${m.subject}`;
    this.compose({
      account: m.account,
      to: to.join(", "),
      cc: cc.join(", "),
      subject,
      body: this.signature(m.account) + this.quote(m),
      inReplyTo: m.messageId ? `<${m.messageId}>` : null,
      references: [...m.references, ...(m.messageId ? [m.messageId] : [])].map((r) => (r.startsWith("<") ? r : `<${r}>`)),
      context: m,
    });
  }

  private async includeAttachments(m: FullMessage) {
    if (!m.attachments.length) return;
    try {
      const refs = await api.messageAttachments(m.account, m.folder, m.uid);
      const ctx = this.draft?.context;
      if (ctx && msgKey(ctx) === msgKey(m)) this.draft!.attachments.push(...refs);
      else refs.forEach((r) => api.removeAttachment(r.token));
    } catch (e) {
      this.notify(t("Original attachments not included: {0}", errorText(e)), "error");
    }
  }

  forward(m: FullMessage) {
    const subject = /^(fwd?|i):/i.test(m.subject) ? m.subject : `Fwd: ${m.subject}`;
    const header = [
      "",
      "",
      t("---------- Forwarded message ----------"),
      `${t("From:")} ${m.from?.name ?? ""} <${m.from?.address ?? ""}>`,
      `${t("Date:")} ${m.date ? new Date(m.date * 1000).toLocaleString(locale) : ""}`,
      `${t("Subject:")} ${m.subject}`,
      `${t("To:")} ${m.to.map((c) => c.address).join(", ")}`,
      "",
    ].join("\n");
    this.compose({ account: m.account, subject, body: this.signature(m.account) + header + (m.text || ""), context: m });
    this.includeAttachments(m);
  }

  /** Reopens a draft saved on the server. */
  editDraft(m: FullMessage) {
    this.compose({
      account: m.account,
      to: m.to.map((c) => c.address).join(", "),
      cc: m.cc.map((c) => c.address).join(", "),
      subject: m.subject,
      body: m.text,
      inReplyTo: m.inReplyTo ? `<${m.inReplyTo}>` : null,
      references: m.references.map((r) => (r.startsWith("<") ? r : `<${r}>`)),
      context: m,
      draftUid: m.uid,
      draftFolder: m.folder,
    });
    this.includeAttachments(m);
  }
}

export const app = new AppState();
