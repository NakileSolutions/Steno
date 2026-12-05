// Live screen banners the user hid for one meeting (consent reminder, project suggestion).
// The Live screen is destroyed when the user opens another section, and the whole window is
// destroyed once left hidden (`app/src-tauri/src/windows.rs`): its state, the module state and
// `sessionStorage` all go with it. `localStorage` outlives both, and only the last meeting id per
// banner is kept, so a new meeting shows the banners again and nothing piles up.

export type LiveBanner = 'consent' | 'project';

const KEY = 'steno.live.dismissed';

function load(): Partial<Record<LiveBanner, string>> {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(KEY) ?? '{}');
    if (!v || typeof v !== 'object') return {};
    const out: Partial<Record<LiveBanner, string>> = {};
    for (const banner of ['consent', 'project'] as const) {
      const id = (v as Record<string, unknown>)[banner];
      if (typeof id === 'string') out[banner] = id;
    }
    return out;
  } catch {
    return {};
  }
}

/** Meeting for which `banner` was hidden, if any. */
export function dismissedFor(banner: LiveBanner): string | null {
  return load()[banner] ?? null;
}

/** Remembers that `banner` is hidden for `meetingId`, until another meeting is dismissed. */
export function dismissBanner(banner: LiveBanner, meetingId: string): void {
  try {
    localStorage.setItem(KEY, JSON.stringify({ ...load(), [banner]: meetingId }));
  } catch {
    // Storage unavailable: the banner stays hidden while the Live screen is open.
  }
}
