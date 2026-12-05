/** Camera notch the island merges with, in points. */
export type Notch = { width: number; height: number };

/** Notch from the island page's `?notch=<width>x<height>` (`island.rs`); none when absent or invalid. */
export function parseNotch(value: string | undefined): Notch | null {
  const m = /^(\d+(?:\.\d+)?)x(\d+(?:\.\d+)?)$/.exec(value ?? '');
  if (!m) return null;
  const width = Number(m[1]);
  const height = Number(m[2]);
  return width > 0 && height > 0 ? { width, height } : null;
}
