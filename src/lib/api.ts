import { invoke } from "@tauri-apps/api/core";
import type { ProviderStatus } from "./aistate";
import { t } from "./i18n";

export type Security = "tls" | "starttls";
export type AuthKind = "password" | "oauth2";

export interface OAuthSettings {
  /** google | microsoft | custom */
  provider: string;
  clientId: string;
  clientSecret: string | null;
  authUrl: string;
  tokenUrl: string;
  scope: string;
}

export interface Account {
  id: string;
  name: string;
  email: string;
  username: string;
  imapHost: string;
  imapPort: number;
  imapSecurity: Security;
  smtpHost: string;
  smtpPort: number;
  smtpSecurity: Security;
  auth: AuthKind;
  oauth: OAuthSettings | null;
  signature: string;
}

export interface PublicAccount extends Account {
  hasSecret: boolean;
  /** secret in the configuration file because the keyring is missing */
  secretFallback: boolean;
}

export interface AiProvider {
  id: string;
  name: string;
  /** "command", or the kind of an AiService */
  kind: string;
  /** address of the service, if the user chooses it */
  endpoint: string;
  model: string;
  command: string;
  /** isolation with bubblewrap */
  sandbox: boolean;
  /** extra folders accessible when isolated */
  allow: string[];
  /** told by the backend: a key is stored (the key itself never comes here) */
  hasKey?: boolean;
  /** the key is in the configuration file because the keyring is missing */
  keyFallback?: boolean;
}

/** An AI service reached with a key (src-tauri/src/ai/adapters.rs). */
export interface AiService {
  kind: string;
  name: string;
  note: string;
  needsKey: boolean;
  customAddress: boolean;
  /** where the user creates a key */
  keyPage: string | null;
}

export interface PresetInfo {
  id: string;
  name: string;
  command: string;
  note: string;
  textOnly: boolean;
  installed: boolean;
}

export interface Config {
  accounts: PublicAccount[];
  providers: AiProvider[];
  defaultProvider: string | null;
  aiStyle: string;
  notifications: boolean;
  /** of what needs the user: a refused sign-in, a stopped daemon */
  alerts: boolean;
  sandboxAvailable: boolean;
  /** linux | macos | windows */
  platform: string;
  /** built-in OAuth credentials: one-click sign-in */
  oauthClients: { google: boolean; microsoft: boolean };
}

export type Role = "inbox" | "sent" | "drafts" | "trash" | "junk" | "archive" | "flagged" | "all";

export interface Folder {
  path: string;
  name: string;
  delimiter: string | null;
  role: Role | null;
  unread: number;
  depth: number;
}

export interface Contact {
  name: string | null;
  address: string;
}

export interface MessageSummary {
  account: string;
  folder: string;
  uid: number;
  messageId: string | null;
  subject: string;
  from: Contact | null;
  to: Contact[];
  date: number | null;
  preview: string;
  seen: boolean;
  flagged: boolean;
  answered: boolean;
  hasAttachments: boolean;
  /** size in bytes (0 = unknown) */
  size?: number;
  draft?: boolean;
}

export interface MessagePage {
  total: number;
  messages: MessageSummary[];
}

/** Startup in one call: configuration and, from the cache, folders and the first page of the Inbox. */
export interface Boot {
  config: Config;
  folders: Record<string, Folder[]>;
  inbox: Record<string, MessagePage>;
}

/** Saved AI triage (key: account + Message-ID). */
export interface TriageEntry {
  account: string;
  messageId: string;
  cat: string;
  why: string;
}

export interface Attachment {
  index: number;
  name: string;
  mime: string;
  size: number;
}

export interface InlinePart {
  cid: string;
  mime: string;
  /** bytes: the content is requested with `inlinePart` */
  size: number;
}

export interface FullMessage {
  account: string;
  uid: number;
  folder: string;
  inReplyTo: string | null;
  draft: boolean;
  subject: string;
  from: Contact | null;
  replyTo: Contact[];
  to: Contact[];
  cc: Contact[];
  date: number | null;
  messageId: string | null;
  references: string[];
  html: string | null;
  text: string;
  attachments: Attachment[];
  inline: InlinePart[];
  flagged: boolean;
  /** the receiving provider authenticated the From domain (DMARC/DKIM) */
  senderVerified: boolean;
}

/** Outgoing attachment: the file stays on the Rust side, here there is only a token. */
export interface AttachmentRef {
  token: string;
  name: string;
  mime: string;
  size: number;
}

export interface Outgoing {
  account: string;
  to: string[];
  cc: string[];
  bcc: string[];
  subject: string;
  body: string;
  inReplyTo?: string | null;
  references?: string[];
  attachments: string[];
  draftUid?: number | null;
  draftFolder?: string | null;
}

// ---------- calendar ----------

export interface CalendarInfo {
  account: string;
  /** URL of the CalDAV collection: identifies the calendar */
  url: string;
  name: string;
  color: string | null;
  readOnly: boolean;
}

export interface CalEvent {
  id: string;
  account: string;
  calendar: string;
  href: string;
  etag: string | null;
  uid: string;
  title: string;
  location: string | null;
  notes: string | null;
  /** Unix ms; for all-day events local midnight */
  start: number;
  end: number;
  allDay: boolean;
  recurring: boolean;
  /** original start of the occurrence (for "delete only this one") */
  occurrence: number;
  /** event page (URL property) */
  url: string | null;
  /** video call provided by the server (Google Meet, Teams…) */
  conference: string | null;
  organizer: Person | null;
  attendees: Person[];
}

export interface Person {
  name: string | null;
  email: string | null;
  status: "accepted" | "declined" | "tentative" | "pending" | null;
}

export interface EventDraft {
  title: string;
  location: string;
  notes: string;
  allDay: boolean;
  /** `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM` (local time) */
  start: string;
  /** for all-day events: last day included */
  end: string;
  /** null = unchanged; "" = none; DAILY | WEEKLY | MONTHLY | YEARLY */
  repeat: string | null;
}

export interface UpdateInfo {
  version: string;
  current: string;
  notes: string | null;
}

export interface DaemonStatus {
  backend: "systemd" | "autostart" | "unsupported";
  enabled: boolean;
  running: boolean;
  state: "starting" | "running" | "paused" | "error" | "stopped";
  /** the state in words, in the user's language */
  detail: string;
  /** this desktop has a tray for the daemon's icon */
  tray: boolean;
}

export interface AccountError {
  account: string;
  message: string;
}

export const api = {
  /** `null` if there is no new version or the app is not installed from a package */
  updateCheck: () => invoke<UpdateInfo | null>("update_check"),
  /** installs the update found and restarts */
  updateInstall: () => invoke<void>("update_install"),
  /** summary of version, system and accounts (servers only), without personal data */
  diagnostics: () => invoke<string>("diagnostics"),
  bootstrap: (limit: number, unifiedLimit: number) => invoke<Boot>("bootstrap", { limit, unifiedLimit }),
  getConfig: () => invoke<Config>("get_config"),
  /** `signIn`: the ticket of the sign-in done for this account, if any */
  testAccount: (account: Account, password: string | null, signIn: number | null) =>
    invoke<string>("test_account", { input: { account, password, signIn } }),
  saveAccount: (account: Account, password: string | null, signIn: number | null) =>
    invoke<{ id: string; inKeyring: boolean }>("save_account", { input: { account, password, signIn } }),
  deleteAccount: (id: string) => invoke<void>("delete_account", { id }),
  oauthConnect: (account: Account) => invoke<number>("oauth_connect", { account }),
  oauthCancel: () => invoke<void>("oauth_cancel"),
  oauthDiscard: (accountId: string, signIn: number) => invoke<void>("oauth_discard", { accountId, signIn }),
  oauthImportGoogle: () => invoke<boolean>("oauth_import_google"),
  oauthSetMicrosoft: (clientId: string) => invoke<void>("oauth_set_microsoft", { clientId }),
  savePreferences: (notifications: boolean, alerts: boolean) => invoke<void>("save_preferences", { notifications, alerts }),
  daemonStatus: () => invoke<DaemonStatus>("daemon_status"),
  daemonSetPaused: (paused: boolean) => invoke<DaemonStatus>("daemon_set_paused", { paused }),
  /** closes the window; `daemon`: and stops the background mail */
  quit: (daemon: boolean) => invoke<void>("quit", { daemon }),
  daemonSetEnabled: (enabled: boolean) => invoke<DaemonStatus>("daemon_set_enabled", { enabled }),
  /** `keys`: those typed now, by provider; "" forgets the stored one */
  saveAiSettings: (providers: AiProvider[], defaultProvider: string | null, aiStyle: string, keys: Record<string, string>) =>
    invoke<void>("save_ai_settings", { settings: { providers, defaultProvider, aiStyle, keys } }),
  listFolders: (account: string) => invoke<Folder[]>("list_folders", { account }),
  /** creates the Archive folder if the server has none; returns the folders */
  ensureArchive: (account: string) => invoke<Folder[]>("ensure_archive", { account }),
  calendarList: (force = false) => invoke<{ calendars: CalendarInfo[]; errors: AccountError[] }>("calendar_list", { force }),
  calendarEvents: (from: number, to: number) => invoke<{ events: CalEvent[]; errors: AccountError[] }>("calendar_events", { from, to }),
  calendarCreate: (account: string, calendar: string, draft: EventDraft) => invoke<void>("calendar_create", { account, calendar, draft }),
  calendarUpdate: (account: string, href: string, etag: string | null, occurrence: number | null, draft: EventDraft) =>
    invoke<void>("calendar_update", { account, href, etag, occurrence, draft }),
  calendarDelete: (account: string, href: string, etag: string | null, occurrence: number | null) =>
    invoke<void>("calendar_delete", { account, href, etag, occurrence }),
  /** from the local cache, instant; `null` = never synced */
  cachedFolders: (account: string) => invoke<Folder[] | null>("cached_folders", { account }),
  cachedMessages: (account: string, folder: string, offset = 0, limit = 50) =>
    invoke<MessagePage | null>("cached_messages", { account, folder, offset, limit }),
  /** `background`: automatic refresh, on the connection that does not block clicks */
  listMessages: (account: string, folder: string, offset = 0, limit = 50, background = false) =>
    invoke<MessagePage>("list_messages", { account, folder, offset, limit, background }),
  /** server search (also in the text), on the background connection */
  searchMessages: (account: string, folder: string, query: string) =>
    invoke<MessagePage>("search_messages", { account, folder, query }),
  /** instant search in the local cache */
  searchLocal: (account: string, folder: string, query: string) =>
    invoke<MessagePage>("search_local", { account, folder, query }),
  /** conversation from the local cache, without network */
  cachedThread: (account: string, ids: string[]) => invoke<MessageSummary[]>("cached_thread", { account, ids }),
  triageGet: (keys: { account: string; messageId: string }[]) => invoke<TriageEntry[]>("triage_get", { keys }),
  triagePut: (entries: TriageEntry[]) => invoke<void>("triage_put", { entries }),
  /** peek: for an export, without marking the message as read */
  getMessage: (account: string, folder: string, uid: number, peek = false) =>
    invoke<FullMessage>("get_message", { account, folder, uid, peek }),
  /** original message as .eml, in a file chosen by the user (null: cancelled) */
  exportEml: (account: string, folder: string, uid: number) => invoke<string | null>("export_eml", { account, folder, uid }),
  /** several .eml files in a folder chosen by the user: [folder, count] */
  exportEmlMany: (items: { account: string; folder: string; uid: number }[]) =>
    invoke<[string, number] | null>("export_eml_many", { items: items.map(({ account, folder, uid }) => ({ account, folder, uid })) }),
  /** prints #print-root to a PDF chosen by the user (null: cancelled) */
  exportPdf: (name: string) => invoke<string | null>("export_pdf", { name }),
  /** bytes of an inline image of the message (ArrayBuffer, no Base64) */
  inlinePart: (account: string, folder: string, uid: number, cid: string) =>
    invoke<ArrayBuffer>("inline_part", { account, folder, uid, cid }),
  /** unread count of a single folder (after an IDLE event) */
  folderUnread: (account: string, path: string) => invoke<number>("folder_unread", { account, path }),
  threadMessages: (account: string, folder: string, uid: number, ids: string[]) =>
    invoke<MessageSummary[]>("thread_messages", { account, folder, uid, ids }),
  /** marks every message of the folder as read */
  markFolderRead: (account: string, folder: string) => invoke<void>("mark_folder_read", { account, folder }),
  setFlag: (account: string, folder: string, uid: number, flag: "seen" | "flagged" | "answered", on: boolean) =>
    invoke<void>("set_flag", { account, folder, uid, flag, on }),
  moveMessage: (account: string, folder: string, uid: number, target: string) =>
    invoke<void>("move_message", { account, folder, uid, target }),
  /** flag on several messages of one folder (multi-selection) */
  setFlags: (account: string, folder: string, uids: number[], flag: "seen" | "flagged", on: boolean) =>
    invoke<void>("set_flags", { account, folder, uids, flag, on }),
  /** moves several messages of one folder (multi-selection) */
  moveMessages: (account: string, folder: string, uids: number[], target: string) =>
    invoke<void>("move_messages", { account, folder, uids, target }),
  /** puts back in `folder` the messages with these Message-IDs, just moved to `target`; how many were found */
  undoMove: (account: string, folder: string, target: string, ids: string[]) =>
    invoke<number>("undo_move", { account, folder, target, ids }),
  deleteMessage: (account: string, folder: string, uid: number) =>
    invoke<void>("delete_message", { account, folder, uid }),
  saveAttachment: (account: string, folder: string, uid: number, index: number) =>
    invoke<string>("save_attachment", { account, folder, uid, index }),
  openLink: (url: string) => invoke<void>("open_link", { url }),
  pickAttachments: () => invoke<AttachmentRef[]>("pick_attachments"),
  messageAttachments: (account: string, folder: string, uid: number) =>
    invoke<AttachmentRef[]>("message_attachments", { account, folder, uid }),
  removeAttachment: (token: string) => invoke<void>("remove_attachment", { token }),
  sendMessage: (message: Outgoing) => invoke<void>("send_message", { message }),
  /** Undo send: the backend keeps the message until it is released or taken back, and sends it if the app closes. */
  holdMessage: (message: Outgoing) => invoke<void>("hold_message", { message }),
  releaseMessage: () => invoke<void>("release_message"),
  /** false: too late, it has already left */
  takeBackMessage: () => invoke<boolean>("take_back_message"),
  saveDraft: (message: Outgoing) => invoke<{ folder: string; uid: number | null }>("save_draft", { message }),
  aiRun: (id: string, providerId: string | null, prompt: string) =>
    invoke<void>("ai_run", { id, providerId, prompt }),
  aiPresets: () => invoke<PresetInfo[]>("ai_presets"),
  aiServices: () => invoke<AiService[]>("ai_services"),
  /** whether each saved provider can work now, without running it or using the network */
  aiStatus: () => invoke<ProviderStatus[]>("ai_status"),
  /** asks a saved service whether address, key and model are right */
  aiCheck: (providerId: string) => invoke<ProviderStatus>("ai_check", { providerId }),
  aiModels: (providerId: string) => invoke<string[]>("ai_models", { providerId }),
  aiTest: (id: string, providerId: string) => invoke<void>("ai_test", { id, providerId }),
  aiInput: (id: string, text: string) => invoke<void>("ai_input", { id, text }),
  aiCancel: (id: string) => invoke<void>("ai_cancel", { id }),
};

export function displayName(c: Contact | null | undefined): string {
  if (!c) return t("Unknown");
  return c.name || c.address.split("@")[0];
}

export function formatContact(c: Contact): string {
  return c.name ? `${c.name} <${c.address}>` : c.address;
}

export function errorText(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : JSON.stringify(e);
}

/** Unique key of a message across accounts and folders. */
export function msgKey(m: { account: string; folder: string; uid: number }): string {
  return `${m.account}\u0000${m.folder}\u0000${m.uid}`;
}
