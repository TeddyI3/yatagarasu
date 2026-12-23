// Size of the whole interface: Ctrl with +, - and 0, or Settings → General.
// The layout needs the smallest window (minWidth and minHeight in
// tauri.conf.json), so a small window grows only as far as it has room.

export const ZOOMS = [0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2];
const MIN_WIDTH = 940;
const MIN_HEIGHT = 560;

/** The value saved, if it is one of ours. */
export const parseZoom = (saved: string | null) => (ZOOMS.includes(Number(saved)) ? Number(saved) : 1);

/** The largest zoom for a window of this size, in logical pixels. Never under 1. */
export const roomFor = (width: number, height: number) => Math.min(2, Math.max(1, Math.floor(Math.min(width / MIN_WIDTH, height / MIN_HEIGHT) * 100) / 100));

/** The step after (1) or before (-1) `now`, which may be between two; null at the end. */
export function nextZoom(now: number, dir: 1 | -1): number | null {
  return (dir > 0 ? ZOOMS.find((z) => z > now + 0.001) : ZOOMS.filter((z) => z < now - 0.001).pop()) ?? null;
}
