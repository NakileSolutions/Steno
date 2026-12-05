import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { LiveState, Meeting } from '../types';
import { live } from '../live.svelte';
import { normalizeLiveState } from '../listening';
import { prefs } from '../prefs.svelte';
import Live from '../../routes/Live.svelte';

const calls = vi.hoisted(() => ({ listAudioDevices: 0 }));
vi.mock('../api', () => ({
  api: {
    getTranscript: async () => [],
    getMeeting: async () => ({ speakers: [], requests: [] }),
    listProjects: async () => [],
    suggestProject: async () => null,
    listAudioDevices: async () => {
      calls.listAudioDevices += 1;
      return { inputs: [{ id: 'synthetic-usb-headset', name: 'Synthetic USB headset', default: false }], outputs: [] };
    },
  },
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const meeting: Meeting = {
  id: 'synthetic-meeting', title: 'Synthetic meeting', title_source: 'user',
  started_at: '2026-01-01T00:00:00Z', ended_at: null, status: 'live', confidential: false,
  agent_provider: null, correlation: 'off', call_app: null, project_id: null,
};

/** What `initLive` does on each `steno://live` event: the whole state is replaced. */
function emitLive(m: Meeting, level: number) {
  const s: LiveState = { ...live.s, state: 'listening', meeting: { ...m }, levels: { me: level, them: level } };
  live.s = normalizeLiveState(s);
  flushSync();
}

let component: ReturnType<typeof mount> | undefined;
let target: HTMLElement;
beforeEach(() => {
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
  vi.stubGlobal('requestAnimationFrame', () => 0);
  vi.stubGlobal('cancelAnimationFrame', () => {});
  Object.defineProperty(HTMLElement.prototype, 'scrollTo', { value: () => {}, configurable: true });
  calls.listAudioDevices = 0;
  prefs.inputDevice = 'synthetic-usb-headset';
});
afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target?.remove();
  live.s = { ...live.s, meeting: null, state: 'idle' };
  prefs.inputDevice = null;
  vi.unstubAllGlobals();
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollTo');
});

describe('Live audio devices', () => {
  it('lists the audio devices once per meeting, not on each live event', async () => {
    target = document.createElement('div');
    document.body.appendChild(target);
    emitLive(meeting, -40);
    component = mount(Live, { target });
    flushSync();
    await tick();
    expect(calls.listAudioDevices).toBe(1);

    // Sound levels arrive four times a second while listening.
    for (let i = 0; i < 10; i++) emitLive(meeting, -40 + i);
    await tick();
    expect(calls.listAudioDevices).toBe(1);

    emitLive({ ...meeting, id: 'synthetic-meeting-2' }, -40);
    await tick();
    expect(calls.listAudioDevices).toBe(2);

    // Another microphone picked in Settings: the list is read again.
    prefs.inputDevice = 'synthetic-desk-mic';
    flushSync();
    await tick();
    expect(calls.listAudioDevices).toBe(3);
  });
});
