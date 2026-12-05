import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { LiveState } from '../types';
import { live } from '../live.svelte';
import { liveAnnouncement } from '../listening';
import LiveAnnouncer from '../components/LiveAnnouncer.svelte';

vi.mock('../api', () => ({
  isTauri: false,
  api: new Proxy({}, { get: () => async () => null }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const MEETING = {
  id: 'synthetic-daily', title: 'Daily Nova', title_source: 'user', started_at: '2026-11-24T10:00:00+01:00', ended_at: null,
  status: 'live', confidential: false, agent_provider: null, correlation: 'on_demand', call_app: 'teams', project_id: null,
} as unknown as LiveState['meeting'];

function state(extra: Partial<LiveState> = {}): LiveState {
  return {
    state: 'idle', meeting: null, levels: { me: -90, them: -90 }, aside: false, mic_muted: false, sidecar: 'stopped',
    last_error: null, pending_requests: 0, call: { active: false, app: null, app_name: null, title: null }, ...extra,
  };
}

const snap = (s: LiveState['state'], sidecar: LiveState['sidecar'] = 'running', micGone = false) => ({ state: s, sidecar, micGone });

describe('liveAnnouncement', () => {
  it('says nothing when nothing a listener cares about changed', () => {
    expect(liveAnnouncement(snap('listening'), snap('listening'))).toBeNull();
    // Audio starting up with the meeting is not a failure.
    expect(liveAnnouncement(snap('idle', 'stopped'), snap('listening', 'starting'))).toBe('Écoute démarrée.');
    expect(liveAnnouncement(snap('listening', 'starting'), snap('listening', 'running'))).toBeNull();
    // The end of the summary is not a change of the listening.
    expect(liveAnnouncement(snap('processing', 'stopped'), snap('idle', 'stopped'))).toBeNull();
  });
  it('announces start, pause, resume and stop', () => {
    expect(liveAnnouncement(snap('idle'), snap('listening'))).toBe('Écoute démarrée.');
    expect(liveAnnouncement(snap('listening'), snap('paused'))).toBe('Écoute mise en pause : rien n’est transcrit jusqu’à la reprise.');
    expect(liveAnnouncement(snap('paused'), snap('listening'))).toBe('Écoute reprise.');
    expect(liveAnnouncement(snap('listening'), snap('processing'))).toBe('Écoute arrêtée : compte rendu en préparation.');
    expect(liveAnnouncement(snap('paused'), snap('idle'))).toBe('Écoute arrêtée.');
  });
  it('announces the audio failing and coming back during a meeting only', () => {
    expect(liveAnnouncement(snap('listening'), snap('listening', 'error'))).toBe('Audio indisponible : rien n’est transcrit.');
    expect(liveAnnouncement(snap('listening', 'error'), snap('listening', 'running'))).toBe('Audio rétabli.');
    expect(liveAnnouncement(snap('idle', 'running'), snap('idle', 'stopped'))).toBeNull();
  });
  it('announces the chosen microphone missing', () => {
    expect(liveAnnouncement(snap('listening'), snap('listening', 'running', true))).toBe('Micro choisi débranché : micro par défaut utilisé.');
    expect(liveAnnouncement(snap('idle'), snap('listening', 'running', true))).toBe('Écoute démarrée. Micro choisi débranché : micro par défaut utilisé.');
  });
});

describe('LiveAnnouncer', () => {
  let target: HTMLElement;
  let app: ReturnType<typeof mount> | null = null;
  const status = () => target.querySelector('[role="status"]');
  const alert = () => target.querySelector('[role="alert"]');
  const set = (extra: Partial<LiveState>) => {
    live.s = state(extra);
    flushSync();
  };

  beforeEach(() => {
    target = document.createElement('div');
    document.body.appendChild(target);
    live.s = state();
    live.ready = false;
  });
  afterEach(() => {
    if (app) unmount(app);
    app = null;
    target.remove();
  });

  it('keeps both regions in the page and changes their text with the live state', () => {
    app = mount(LiveAnnouncer, { target, props: { micGone: false } });
    flushSync();
    // Present and empty before anything happens: screen readers only announce a change.
    expect(status()?.getAttribute('aria-live')).toBe('polite');
    expect(status()?.textContent).toBe('');
    expect(alert()?.textContent).toBe('');

    // The first state read from the core is where the window opens: nothing to announce.
    live.ready = true;
    set({ state: 'idle' });
    expect(status()?.textContent).toBe('');

    // Started from the shortcut or the menu bar, paused by voice, resumed, stopped.
    set({ state: 'listening', meeting: MEETING, sidecar: 'running' });
    expect(status()?.textContent).toBe('Écoute démarrée.');
    set({ state: 'paused', meeting: MEETING, sidecar: 'running' });
    expect(status()?.textContent).toContain('pause');
    set({ state: 'listening', meeting: MEETING, sidecar: 'running' });
    expect(status()?.textContent).toBe('Écoute reprise.');

    // The audio sidecar fails: announced, and its error goes to the alert region.
    set({ state: 'listening', meeting: MEETING, sidecar: 'error', last_error: 'Capture audio interrompue' });
    expect(status()?.textContent).toBe('Audio indisponible : rien n’est transcrit.');
    expect(alert()?.textContent).toBe('Capture audio interrompue');

    set({ state: 'processing', meeting: MEETING, sidecar: 'stopped' });
    expect(status()?.textContent).toBe('Écoute arrêtée : compte rendu en préparation.');
    expect(alert()?.textContent).toBe('');
  });

  it('does not announce the state the window opens on', () => {
    live.s = state({ state: 'paused', meeting: MEETING, sidecar: 'running' });
    live.ready = true;
    app = mount(LiveAnnouncer, { target, props: {} });
    flushSync();
    expect(status()?.textContent).toBe('');
  });

  it('announces the chosen microphone missing', () => {
    live.ready = true;
    live.s = state({ state: 'listening', meeting: MEETING, sidecar: 'running' });
    const props = $state({ micGone: false });
    app = mount(LiveAnnouncer, { target, props });
    flushSync();
    props.micGone = true;
    flushSync();
    expect(status()?.textContent).toBe('Micro choisi débranché : micro par défaut utilisé.');
  });
});
