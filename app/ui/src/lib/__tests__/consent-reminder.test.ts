import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import type { LiveState, Meeting } from '../types';
import { prefs } from '../prefs.svelte';
import { consentReminder, dismissConsent, showConsentReminder } from '../consentReminder.svelte';

// The consent reminder (`privacy.consent_reminder`) is shown on the Live screen and in the menu
// bar panel (issue #453). Hiding it in one hides it in the other, for that meeting only. The two
// are separate windows: the hidden meeting lives in `localStorage`, under the key the Live
// screen's banners use (`steno.live.dismissed`, `{ consent?: id, project?: id }`).

const KEY = 'steno.live.dismissed';
const meeting = { id: 'synthetic-meeting-a' } as Meeting;
const state = (st: LiveState['state'], m: Meeting | null = meeting) => ({ state: st, meeting: m });

beforeEach(() => {
  localStorage.clear();
  consentReminder.dismissed = null;
  prefs.consentReminder = true;
});
afterEach(() => localStorage.clear());

describe('consent reminder', () => {
  it('is shown while a meeting is listening or paused, not while idle or processing', () => {
    expect(showConsentReminder(state('listening'))).toBe(true);
    expect(showConsentReminder(state('paused'))).toBe(true);
    expect(showConsentReminder(state('processing'))).toBe(false);
    expect(showConsentReminder(state('idle', null))).toBe(false);
  });

  it('is not shown when the setting is off', () => {
    prefs.consentReminder = false;
    expect(showConsentReminder(state('listening'))).toBe(false);
  });

  it('once hidden, stays hidden for that meeting only', () => {
    dismissConsent(meeting.id);
    expect(showConsentReminder(state('listening'))).toBe(false);
    expect(showConsentReminder(state('listening', { id: 'synthetic-meeting-b' } as Meeting))).toBe(true);
  });

  it('is saved under the Live banners key, keeping the other banners', () => {
    localStorage.setItem(KEY, JSON.stringify({ project: 'synthetic-meeting-z' }));
    dismissConsent(meeting.id);
    expect(JSON.parse(localStorage.getItem(KEY) ?? '{}')).toEqual({ project: 'synthetic-meeting-z', consent: meeting.id });
  });

  it('follows a dismissal made in another window', () => {
    localStorage.setItem(KEY, JSON.stringify({ consent: meeting.id }));
    window.dispatchEvent(new StorageEvent('storage', { key: KEY }));
    expect(consentReminder.dismissed).toBe(meeting.id);
    expect(showConsentReminder(state('listening'))).toBe(false);
  });

  it('reads a missing or malformed value as nothing hidden', () => {
    for (const raw of ['not json', '[]', '{"consent": 4}', 'null']) {
      localStorage.setItem(KEY, raw);
      window.dispatchEvent(new StorageEvent('storage', { key: KEY }));
      expect(consentReminder.dismissed).toBeNull();
    }
  });
});
