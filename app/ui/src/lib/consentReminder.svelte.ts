// Consent reminder at the start of each listening (`privacy.consent_reminder`), shown on the Live
// screen and in the menu bar panel. Hiding it in one hides it in the other, for that meeting only.
// The panel and the main window are separate webviews, and the main window is destroyed once left
// hidden (`app/src-tauri/src/windows.rs`), so the hidden meeting is kept in `localStorage`, which
// they share, under the key and format the Live screen's banners use (`steno.live.dismissed`,
// `{ consent?: id, project?: id }`): only the last meeting id is kept, a new meeting shows it again.

import type { LiveState, Meeting } from './types';
import { consentToCopy, prefs } from './prefs.svelte';
import { projects } from './projects.svelte';
import { copyText, toast } from './ui.svelte';
import { t } from './i18n.svelte';

const KEY = 'steno.live.dismissed';

function stored(): Record<string, unknown> {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(KEY) ?? '{}');
    return v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : {};
  } catch {
    return {};
  }
}

function read(): string | null {
  const id = stored().consent;
  return typeof id === 'string' ? id : null;
}

/** Meeting for which the reminder was hidden, in this window or another one. */
export const consentReminder = $state<{ dismissed: string | null }>({ dismissed: read() });

if (typeof window !== 'undefined') {
  // Hidden in the other window: `storage` fires there; `focus` covers a webview that missed it.
  const reload = () => (consentReminder.dismissed = read());
  window.addEventListener('storage', (e) => {
    if (e.key === KEY || e.key === null) reload();
  });
  window.addEventListener('focus', reload);
}

/** True while a meeting is listening (or paused), the reminder is on and not hidden for it. */
export function showConsentReminder(s: Pick<LiveState, 'meeting' | 'state'>): boolean {
  return !!s.meeting && prefs.consentReminder && consentReminder.dismissed !== s.meeting.id && s.state !== 'processing' && s.state !== 'idle';
}

/** Hides the reminder for `meetingId`, in every window. */
export function dismissConsent(meetingId: string): void {
  consentReminder.dismissed = meetingId;
  try {
    localStorage.setItem(KEY, JSON.stringify({ ...stored(), consent: meetingId }));
  } catch {
    // Storage unavailable: hidden in this window only.
  }
}

/** Copies the consent message (in the meeting's project language if set), then hides the reminder. */
export async function copyConsent(meeting: Pick<Meeting, 'id' | 'project_id'> | null): Promise<void> {
  const lang = projects.list.find((p) => p.id === meeting?.project_id)?.language;
  if (await copyText(consentToCopy(lang))) {
    toast(t('Message copié : collez-le dans le chat de l’appel.'));
    if (meeting) dismissConsent(meeting.id);
  }
}
