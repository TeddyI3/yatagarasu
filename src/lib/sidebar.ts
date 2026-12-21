// Sidebar layout kept between sessions: whether the sidebar pane is hidden
// (only the rail stays), the accounts whose folders are folded (issue #7) and
// the account the window is limited to (null: all accounts). Pure functions with no imports, so the
// tests in tests/sidebar.test.ts run under plain Node.

export interface SidebarPrefs {
  /** sidebar pane hidden: only the rail shows */
  mini: boolean;
  /** accounts whose folders are hidden, by account id */
  folded: string[];
  /** account the sidebar and the rail are limited to; null = all accounts */
  scope: string | null;
}

export const SIDEBAR_KEY = "sidebar";

/** Reads the saved value, keeping only what is valid; anything else gives the default layout. */
export function parseSidebar(raw: string | null): SidebarPrefs {
  try {
    const v = JSON.parse(raw ?? "null");
    if (!v || typeof v !== "object" || Array.isArray(v)) return { mini: false, folded: [], scope: null };
    const folded = Array.isArray(v.folded) ? v.folded.filter((x: unknown): x is string => typeof x === "string" && x !== "") : [];
    const scope = typeof v.scope === "string" && v.scope !== "" ? v.scope : null;
    return { mini: v.mini === true, folded: [...new Set<string>(folded)], scope };
  } catch {
    return { mini: false, folded: [], scope: null };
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

/** Limits the window to one account, or to none (null); an account that no longer exists means all. */
export function withScope(p: SidebarPrefs, scope: string | null, existing: readonly string[]): SidebarPrefs {
  return { ...p, scope: scope && existing.includes(scope) ? scope : null };
}

/** Unread count as shown on an icon: the number, or 99+. */
export function shortCount(n: number): string {
  return n > 99 ? "99+" : String(n);
}
