import type { Folder } from "./api.js";

export interface FolderRow {
  f: Folder;
  /** indentation in the sidebar (not `f.depth`: some parents are not shown) */
  depth: number;
}

/**
 * Folder tree for the sidebar.
 *
 * Special folders (Inbox, Sent…) are at the top, in the server's order, with
 * their subfolders below them (e.g. "Archive/TLDR" under Archive). The others
 * form a tree sorted by name. A folder whose parent is not listed (e.g.
 * "[Gmail]/Important": "[Gmail]" cannot be opened) moves up to the first
 * visible ancestor or to the top level, instead of ending up indented under
 * the previous folder.
 */
export function folderTree(all: Folder[]): { favorites: FolderRow[]; others: FolderRow[] } {
  const fs = all.filter((f) => !isNotes(f));
  const byPath = new Map(fs.map((f) => [f.path, f]));
  const children = new Map<string, Folder[]>();
  const roots: Folder[] = [];

  for (const f of fs) {
    if (f.role) continue;
    const parent = visibleParent(f, byPath);
    if (parent) children.set(parent.path, [...(children.get(parent.path) ?? []), f]);
    else roots.push(f);
  }

  const byName = (a: Folder, b: Folder) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" });
  const walk = (f: Folder, depth: number, out: FolderRow[]) => {
    out.push({ f, depth });
    for (const c of (children.get(f.path) ?? []).sort(byName)) walk(c, depth + 1, out);
  };

  const favorites: FolderRow[] = [];
  for (const f of fs) if (f.role) walk(f, 0, favorites);
  const others: FolderRow[] = [];
  for (const f of roots.sort(byName)) walk(f, 0, others);
  return { favorites, others };
}

/**
 * A top-level "Notes" folder is where iPhone/Mac Notes stores notes over IMAP
 * (on iCloud and Gmail): it is not mail, and Apple Mail indeed hides it. Its
 * subfolders are hidden too.
 */
function isNotes(f: Folder) {
  const top = f.delimiter ? f.path.split(f.delimiter)[0] : f.path;
  return !f.role && top.toLowerCase() === "notes";
}

/** Nearest ancestor present in the list (`null` if there is none). */
function visibleParent(f: Folder, byPath: Map<string, Folder>): Folder | null {
  const d = f.delimiter;
  if (!d) return null;
  let path = f.path;
  for (let i = path.lastIndexOf(d); i > 0; i = path.lastIndexOf(d)) {
    path = path.slice(0, i);
    const p = byPath.get(path);
    if (p) return p;
  }
  return null;
}
