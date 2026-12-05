import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { LiveState, Meeting } from '../types';
import { live } from '../live.svelte';
import { i18n } from '../i18n.svelte';
import { SIDECAR_LABEL, sidecarLabel } from '../sidecar';
import Live from '../../routes/Live.svelte';

vi.mock('../api', () => ({
  api: {
    getTranscript: async () => [],
    getMeeting: async () => ({ speakers: [], requests: [] }),
    listProjects: async () => [],
    suggestProject: async () => null,
  },
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const STATES: LiveState['sidecar'][] = ['running', 'starting', 'stopped', 'missing', 'error'];

const meeting: Meeting = {
  id: 'synthetic-meeting', title: 'Synthetic meeting', title_source: 'user',
  started_at: '2026-01-01T00:00:00Z', ended_at: null, status: 'live', confidential: false,
  agent_provider: null, correlation: 'off', call_app: null, project_id: null,
};

afterEach(() => {
  i18n.lang = 'fr';
});

describe('audio helper state label', () => {
  for (const lang of ['fr', 'en'] as const) {
    it(`every state the core reports has a readable label (${lang})`, () => {
      i18n.lang = lang;
      for (const state of STATES) {
        const label = sidecarLabel(state);
        // Not the raw token ("Audio : missing"), and no unfilled variable.
        expect(label, state).not.toMatch(new RegExp(`Audio ?: ${state}`));
        expect(label, state).not.toMatch(/\{\w+\}/);
        expect(label.trim(), state).not.toBe('');
      }
    });
  }

  it('is translated', () => {
    i18n.lang = 'fr';
    expect(sidecarLabel('missing')).toBe('Module audio introuvable : lancez steno doctor');
    i18n.lang = 'en';
    expect(sidecarLabel('missing')).toBe('Audio helper not found: run steno doctor');
    expect(sidecarLabel('starting')).toBe('Starting audio…');
  });

  it('every state has its own label', () => {
    expect(new Set(STATES.map((s) => SIDECAR_LABEL[s])).size).toBe(STATES.length);
  });

  it('an unknown state from a newer core falls back to the raw value', () => {
    i18n.lang = 'en';
    expect(sidecarLabel('paused_by_os')).toBe('Audio: paused_by_os');
    expect(sidecarLabel('toString')).toBe('Audio: toString');
  });
});

describe('Live screen audio warning', () => {
  let component: ReturnType<typeof mount> | undefined;
  let target: HTMLElement;
  beforeEach(() => {
    vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
    vi.stubGlobal('requestAnimationFrame', () => 0);
    vi.stubGlobal('cancelAnimationFrame', () => {});
    Object.defineProperty(HTMLElement.prototype, 'scrollTo', { value: () => {}, configurable: true });
  });
  afterEach(async () => {
    if (component) await unmount(component);
    component = undefined;
    target?.remove();
    live.s = { ...live.s, meeting: null, state: 'idle', sidecar: 'starting' };
    vi.unstubAllGlobals();
    Reflect.deleteProperty(HTMLElement.prototype, 'scrollTo');
  });

  async function render(sidecar: LiveState['sidecar'], lang: 'fr' | 'en') {
    i18n.lang = lang;
    target = document.createElement('div');
    document.body.appendChild(target);
    live.s = { ...live.s, meeting, state: 'listening', sidecar };
    component = mount(Live, { target });
    flushSync();
    await tick();
    return target.querySelector('.sub .warn')?.textContent ?? null;
  }

  it('shows a translated sentence, not the raw state', async () => {
    expect(await render('missing', 'fr')).toBe('Module audio introuvable : lancez steno doctor');
  });

  it('in English too', async () => {
    expect(await render('error', 'en')).toBe('Audio error: see Settings → Sound and shortcuts');
  });

  it('no warning while the audio runs', async () => {
    expect(await render('running', 'fr')).toBeNull();
  });
});
