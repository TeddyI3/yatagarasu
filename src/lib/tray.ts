// Where the window opens when it is asked from outside: a choice in the tray, a click on a
// notification (src-tauri/src/tray.rs and idle.rs). It arrives as text, from another process:
// what is not in this list is ignored.

export type Target =
  | { to: "inbox" | "drafts" | "calendar" | "settings" | "compose" | "refresh" }
  | { to: "mail"; account: string; uid: number };

const PLACES = ["inbox", "drafts", "calendar", "settings", "compose", "refresh"] as const;

export function parseTarget(text: unknown): Target | null {
  if (typeof text !== "string") return null;
  const place = PLACES.find((p) => p === text);
  if (place) return { to: place };
  const mail = text.match(/^mail:([\w-]+):([1-9]\d{0,9})$/);
  return mail && { to: "mail", account: mail[1], uid: Number(mail[2]) };
}
