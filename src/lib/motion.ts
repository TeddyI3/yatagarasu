// Animations: "full" (macOS style, transform/opacity only, so WebKit runs them
// on the GPU compositor) or "reduced". Without a choice, the system's
// "reduce motion" setting decides.

export type Motion = "full" | "reduced";

const KEY = "motion";

export function getMotion(): Motion {
  const saved = localStorage.getItem(KEY);
  if (saved === "full" || saved === "reduced") return saved;
  return matchMedia("(prefers-reduced-motion: reduce)").matches ? "reduced" : "full";
}

export function setMotion(m: Motion) {
  localStorage.setItem(KEY, m);
  applyMotion(m);
}

export function applyMotion(m: Motion = getMotion()) {
  document.documentElement.dataset.motion = m;
}
