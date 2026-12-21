// Sidebar layout kept between sessions (issue #7): the icon-only mode and the
// accounts whose folders are folded. Pure functions with no imports, so the
// tests in tests/sidebar.test.ts run under plain Node.

export interface SidebarPrefs {
  /** icon-only sidebar */
  mini: boolean;
  /** accounts whose folders are hidden, by account id */
  folded: string[];
}

export const SIDEBAR_KEY = "sidebar";

/** Reads the saved value, keeping only what is valid; anything else gives the default layout. */
export function parseSidebar(raw: string | null): SidebarPrefs {
  try {
    const v = JSON.parse(raw ?? "null");
    if (!v || typeof v !== "object" || Array.isArray(v)) return { mini: false, folded: [] };
    const folded = Array.isArray(v.folded) ? v.folded.filter((x: unknown): x is string => typeof x === "string" && x !== "") : [];
    return { mini: v.mini === true, folded: [...new Set<string>(folded)] };
  } catch {
    return { mini: false, folded: [] };
  }
}

/** Folds or unfolds one account, leaving the others as they are; drops accounts that no longer exist. */
export function toggleFolded(p: SidebarPrefs, account: string, existing: readonly string[]): SidebarPrefs {
  const keep = p.folded.filter((id) => id !== account && existing.includes(id));
  return { ...p, folded: p.folded.includes(account) ? keep : [...keep, account] };
}

export function toggleMini(p: SidebarPrefs): SidebarPrefs {
  return { ...p, mini: !p.mini };
}

/** Unread count as shown on an icon: the number, or 99+. */
export function shortCount(n: number): string {
  return n > 99 ? "99+" : String(n);
}
