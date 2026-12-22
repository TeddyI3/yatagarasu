// Menu items shared by the message list and the reader: "Move to" folders and
// the actions on a multi-selection.
import { app, roleTitle } from "./state.svelte.js";
import { folderTree } from "./folders.js";
import { t } from "./i18n";
import type { MenuItem } from "./components/ContextMenu.svelte";

const roleIcon: Record<string, string> = { flagged: "flag" };

/** Folders of an account for "Move to", except `exclude`. */
export function moveToItems(account: string, exclude: string | null, action: (path: string) => void): MenuItem[] {
  const tree = folderTree(app.folders[account] ?? []);
  return [...tree.favorites, ...tree.others]
    .filter((x) => x.f.path !== exclude)
    .map(({ f, depth }) => ({
      label: `${" ".repeat(depth)}${(f.role && roleTitle[f.role]) || f.name}`,
      icon: f.role ? (roleIcon[f.role] ?? f.role) : "folder",
      action: () => action(f.path),
    }));
}

/** "Export" submenu for one message. */
export function exportItems(m: { account: string; folder: string; uid: number }): MenuItem[] {
  return [
    { label: t("PDF…"), icon: "download", hint: "Ctrl+P", action: () => app.exportPdf([m]) },
    { label: t("Original message (.eml)…"), icon: "envelope", action: () => app.exportEml(m) },
  ];
}

/** Role shared by the folders of the selected messages (null if they differ). */
export function pickedRole(): string | null {
  const roles = new Set(app.pickedMessages.map((m) => app.folderOf(m.account, m.folder)?.role ?? ""));
  return roles.size === 1 ? [...roles][0] || null : null;
}

/** Actions on the multi-selection (right click on it, "Move to" in the reader). */
export function pickedMenuItems(): MenuItem[] {
  const list = app.pickedMessages;
  const role = pickedRole();
  const accounts = new Set(list.map((m) => m.account));
  const folders = new Set(list.map((m) => m.folder));
  const account = accounts.size === 1 ? list[0].account : null;
  const items: MenuItem[] = [
    list.some((m) => !m.seen)
      ? { label: t("Mark as read"), icon: "envelopeOpen", hint: "U", action: () => app.pickedFlag("seen", true) }
      : { label: t("Mark as unread"), icon: "envelope", hint: "U", action: () => app.pickedFlag("seen", false) },
    list.some((m) => !m.flagged)
      ? { label: t("Flag"), icon: "flag", hint: "L", action: () => app.pickedFlag("flagged", true) }
      : { label: t("Unflag"), icon: "flag", hint: "L", action: () => app.pickedFlag("flagged", false) },
    "sep",
  ];
  if (role !== "archive" && role !== "all") items.push({ label: t("verb|Archive"), icon: "archive", hint: "E", action: () => app.pickedMoveTo("archive") });
  if (role !== "junk") items.push({ label: t("Move to Junk"), icon: "junk", action: () => app.pickedMoveTo("junk") });
  const targets = account ? moveToItems(account, folders.size === 1 ? list[0].folder : null, (path) => app.pickedMoveToFolder(account, path)) : [];
  items.push({
    label: account ? t("Move to") : t("Move to (one account at a time)"),
    icon: "folder",
    disabled: !targets.length,
    items: targets,
  });
  items.push(
    {
      label: t("Export"),
      icon: "download",
      items: [
        { label: t("PDF (one file)…"), icon: "download", hint: "Ctrl+P", action: () => app.exportPdf(app.pickedMessages) },
        { label: t("Original messages (.eml)…"), icon: "envelope", action: () => app.pickedExportEml() },
      ],
    },
    "sep",
    { label: t("Delete"), icon: "trash", hint: t("Del"), danger: true, disabled: role === "trash", action: () => app.pickedMoveTo("trash") },
    "sep",
    { label: t("Deselect all"), icon: "close", hint: "Esc", action: () => app.clearPicked() },
  );
  return items;
}
