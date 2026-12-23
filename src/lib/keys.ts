// What a key press means for the app, and when the focus ring shows.
//
// On Linux the window manager lives on Super and Alt (Hyprland, KWin, GNOME):
// they are never ours, alone or with another key. WebKitGTK does not help: Super
// arrives as an ordinary key, and the keys pressed with it carry no metaKey, so
// Super+E looked like a plain E and archived the open message, and Super alone
// counted as "using the keyboard" and lit the focus ring of the last thing
// clicked (issue #10). So Super is followed here, key by key.

export interface KeyPress {
  key: string;
  code?: string;
  ctrlKey: boolean;
  altKey: boolean;
  metaKey: boolean;
}

/** the window manager's key, as the different engines call it */
const SUPER = new Set(["Super", "Meta", "OS", "Hyper"]);
/** keys that do nothing by themselves */
const LONE = new Set([...SUPER, "Alt", "AltGraph", "Control", "Shift", "CapsLock", "NumLock", "ScrollLock", "Fn", "FnLock", "Unidentified"]);

/** Tab, also backwards: WebKitGTK gives Shift+Tab the key "Unidentified" (ISO_Left_Tab), only the code tells. */
export const isTab = (e: { key: string; code?: string }) => e.key === "Tab" || e.code === "Tab";

/** Whether Super is down, from the presses and releases seen. */
export class HeldSuper {
  /** a release the window manager kept for itself must not switch the shortcuts off for good */
  static readonly FORGET = 4000;
  private since: number | null = null;

  see(type: string, key: string, now: number) {
    if (SUPER.has(key)) this.since = type === "keydown" ? now : null;
  }
  /** the window lost the focus: whatever happens to the key now is not seen */
  forget() {
    this.since = null;
  }
  held(now: number) {
    return this.since !== null && now - this.since < HeldSuper.FORGET;
  }
}

/**
 * "command": with the shortcut key (Ctrl; ⌘ too on a Mac). "plain": the key
 * alone or with Shift. null: not for the app, that is a modifier on its own, or
 * any key while Alt or the window manager's key is held.
 */
export function pressOf(e: KeyPress, mac: boolean, superHeld = false): "command" | "plain" | null {
  if ((LONE.has(e.key) && !isTab(e)) || e.altKey) return null;
  if (mac) return e.metaKey || e.ctrlKey ? "command" : "plain";
  if (e.metaKey || superHeld) return null;
  return e.ctrlKey ? "command" : "plain";
}

// ---------- in the window ----------

const isMac = () => /^Mac/i.test(navigator.platform);
const superKey = new HeldSuper();

/** What this key press means here and now (see `pressOf`). */
export const press = (e: KeyboardEvent) => pressOf(e, isMac(), superKey.held(e.timeStamp));

/** Ctrl+click (⌘+click on a Mac): adds to a selection. */
export const addsToSelection = (e: MouseEvent) => e.ctrlKey || (isMac() && e.metaKey);

/**
 * Follows Super, and marks <html data-pointer> while the mouse is what is being
 * used: the focus ring then waits for a key that is really for the app
 * (app.css). Returns the function that stops it.
 */
export function watchKeys(): () => void {
  const root = document.documentElement;
  const onKey = (e: KeyboardEvent) => {
    superKey.see(e.type, e.key, e.timeStamp);
    if (e.type === "keydown" && press(e)) delete root.dataset.pointer;
  };
  const onPointer = () => (root.dataset.pointer = "");
  const onBlur = () => {
    superKey.forget();
    // the focus went into an email's frame, whose keys are not seen here
    if (document.activeElement?.tagName === "IFRAME") delete root.dataset.pointer;
  };
  window.addEventListener("keydown", onKey, true);
  window.addEventListener("keyup", onKey, true);
  window.addEventListener("pointerdown", onPointer, true);
  window.addEventListener("blur", onBlur);
  return () => {
    window.removeEventListener("keydown", onKey, true);
    window.removeEventListener("keyup", onKey, true);
    window.removeEventListener("pointerdown", onPointer, true);
    window.removeEventListener("blur", onBlur);
  };
}
