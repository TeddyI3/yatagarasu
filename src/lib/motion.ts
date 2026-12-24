// Motion & animations: "smooth" or "reduced". The values (durations, curves, entrances) are the
// --motion-* tokens of src/app.css; this file only decides which of the two applies.
//
// Precedence: the system's "reduce motion" decides, until the user picks the other option here; that
// choice then wins, both ways. Picking what the system already asks for is not an exception to
// remember: from there on the app follows the system again, also while it is open.

export type Motion = "smooth" | "reduced";

const KEY = "motion";
const system = () => matchMedia("(prefers-reduced-motion: reduce)");

/** What was saved, if it still means something ("full" is the "macOS style" of 0.4 and before). */
export function parseMotion(saved: string | null): Motion | null {
  if (saved === "full") return "smooth";
  return saved === "smooth" || saved === "reduced" ? saved : null;
}

/** What to remember of a choice: null if it is the system's own. */
export function toSave(choice: Motion, systemReduces: boolean): Motion | null {
  return choice === (systemReduces ? "reduced" : "smooth") ? null : choice;
}

export function getMotion(): Motion {
  return parseMotion(localStorage.getItem(KEY)) ?? (system().matches ? "reduced" : "smooth");
}

export function setMotion(m: Motion) {
  const keep = toSave(m, system().matches);
  if (keep) localStorage.setItem(KEY, keep);
  else localStorage.removeItem(KEY);
  apply();
}

/** A --motion-* token in milliseconds, for what is animated from a script; 0 with reduced motion. */
export function motionMs(token: "fast" | "normal" | "slow" | "open"): number {
  if (getMotion() === "reduced") return 0;
  const value = getComputedStyle(document.documentElement).getPropertyValue(`--motion-${token}`);
  return parseFloat(value) * (/\dms/.test(value) ? 1 : 1000);
}

function apply() {
  document.documentElement.dataset.motion = getMotion();
}

/** Applies the preference, and follows the system's when it changes. */
export function startMotion() {
  apply();
  system().addEventListener("change", apply);
}

/** Calls back when the system's setting changes; returns how to stop. */
export function onSystemMotion(changed: () => void): () => void {
  const query = system();
  query.addEventListener("change", changed);
  return () => query.removeEventListener("change", changed);
}
