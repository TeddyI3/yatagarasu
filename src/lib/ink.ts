/**
 * Text on a colour that the user or a calendar chose (#rrggbb): black or white,
 * whichever reads better. One of the two always has a contrast of at least 4.58:1.
 */
export function inkOn(color: string): string {
  const n = parseInt(color.slice(1, 7), 16);
  const lin = (v: number) => ((v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
  const lum = 0.2126 * lin((n >> 16) & 255) + 0.7152 * lin((n >> 8) & 255) + 0.0722 * lin(n & 255);
  // contrast with white 1.05 / (lum + 0.05), with black (lum + 0.05) / 0.05
  return (lum + 0.05) ** 2 > 1.05 * 0.05 ? "#000" : "#fff";
}
