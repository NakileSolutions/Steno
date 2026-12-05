import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { LiveState, Meeting } from '../types';
import { live } from '../live.svelte';
import { prefs } from '../prefs.svelte';
import { consentReminder } from '../consentReminder.svelte';
import Tray from '../../routes/Tray.svelte';

// The menu bar panel shows the consent reminder while a meeting is listening, like the Live
// screen: users who start from the panel never open the main window (issue #453).

vi.mock('../api', () => ({
  isTauri: true,
  openMain: () => {},
  openExternal: () => {},
  api: new Proxy({}, { get: (_, k: string) => async () => (k === 'getSettings' ? {} : k === 'liveState' || k === 'suggestProject' ? null : []) }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const REMINDER = 'Prévenez les participants que la réunion est transcrite.';
const meeting = {
  id: 'synthetic-meeting-a', title: 'Synthetic meeting', title_source: 'user',
  started_at: '2026-01-01T00:00:00Z', ended_at: null, status: 'live', confidential: false,
  agent_provider: null, correlation: 'off', call_app: null, project_id: null,
} as Meeting;

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;
let writeText: ReturnType<typeof vi.fn>;

async function open(state: LiveState['state'] = 'listening', m: Meeting | null = meeting) {
  live.s = { ...live.s, meeting: m, state };
  component = mount(Tray, { target });
  for (let i = 0; i < 4; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const button = (name: string) =>
  [...target.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === name || b.textContent?.trim() === name) ?? null;

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  localStorage.clear();
  consentReminder.dismissed = null;
  prefs.consentReminder = true;
  writeText = vi.fn(async () => {});
  vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText } });
});

afterEach(() => {
  if (component) unmount(component);
  component = null;
  target.remove();
  live.s = { ...live.s, meeting: null, state: 'idle' };
  localStorage.clear();
  vi.unstubAllGlobals();
});

describe('menu bar panel: consent reminder', () => {
  it('is shown while listening, with a copy and a labelled close button', async () => {
    await open();
    expect(target.textContent).toContain(REMINDER);
    expect(button('Copier le message')).not.toBeNull();
    expect(button('Masquer le rappel')).not.toBeNull();
  });

  it('comes before the stop button in the focus order', async () => {
    await open();
    const all = [...target.querySelectorAll('button')];
    const copy = all.indexOf(button('Copier le message')!);
    expect(copy).toBeGreaterThanOrEqual(0);
    expect(copy).toBeLessThan(all.indexOf(button('Arrêter l’écoute')!));
  });

  it('is not shown when idle, when the setting is off, or once hidden for this meeting', async () => {
    await open('idle', null);
    expect(target.textContent).not.toContain(REMINDER);
    unmount(component!);

    prefs.consentReminder = false;
    await open();
    expect(target.textContent).not.toContain(REMINDER);
    unmount(component!);

    prefs.consentReminder = true;
    localStorage.setItem('steno.live.dismissed', JSON.stringify({ consent: meeting.id }));
    window.dispatchEvent(new StorageEvent('storage', { key: 'steno.live.dismissed' }));
    await open();
    expect(target.textContent).not.toContain(REMINDER);
  });

  it('closing it hides it for this meeting, in every window', async () => {
    await open();
    button('Masquer le rappel')!.click();
    flushSync();
    expect(target.textContent).not.toContain(REMINDER);
    expect(JSON.parse(localStorage.getItem('steno.live.dismissed') ?? '{}').consent).toBe(meeting.id);
  });

  it('copying the message puts it on the clipboard and hides the reminder', async () => {
    await open();
    button('Copier le message')!.click();
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
    expect(writeText).toHaveBeenCalledTimes(1);
    expect(String(writeText.mock.calls[0][0])).not.toBe('');
    expect(target.textContent).not.toContain(REMINDER);
    expect(consentReminder.dismissed).toBe(meeting.id);
  });
});
