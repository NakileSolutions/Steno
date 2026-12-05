import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting } from '../types';
import { live } from '../live.svelte';
import { toasts } from '../ui.svelte';
import Live from '../../routes/Live.svelte';

// The live "Confidentielle" switch follows the meeting: a failed change must not leave it in the
// clicked state.

const mocks = vi.hoisted(() => ({ setLiveConfidential: vi.fn() }));
vi.mock('../api', () => ({
  api: {
    getTranscript: async () => [],
    getMeeting: async () => ({ speakers: [], requests: [] }),
    listProjects: async () => [],
    suggestProject: async () => null,
    setLiveConfidential: (...a: unknown[]) => mocks.setLiveConfidential(...a),
  },
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const meeting: Meeting = {
  id: 'synthetic-meeting', title: 'Synthetic meeting', title_source: 'user',
  started_at: '2026-01-01T00:00:00Z', ended_at: null, status: 'live', confidential: false,
  agent_provider: null, correlation: 'off', call_app: null, project_id: null,
};

let component: ReturnType<typeof mount> | undefined;
let target: HTMLElement;
beforeEach(() => {
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
  vi.stubGlobal('requestAnimationFrame', () => 0);
  vi.stubGlobal('cancelAnimationFrame', () => {});
  Object.defineProperty(HTMLElement.prototype, 'scrollTo', { value: () => {}, configurable: true });
  mocks.setLiveConfidential.mockReset();
});
afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target?.remove();
  live.s = { ...live.s, meeting: null, state: 'idle' };
  toasts.list = [];
  vi.unstubAllGlobals();
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollTo');
});

async function settle() {
  for (let i = 0; i < 4; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

describe('live confidential switch', () => {
  for (const confidential of [false, true]) {
    it(`goes back to ${confidential ? 'on' : 'off'} when the change fails`, async () => {
      mocks.setLiveConfidential.mockRejectedValue(new Error('synthetic failure'));
      target = document.createElement('div');
      document.body.appendChild(target);
      live.s = { ...live.s, meeting: { ...meeting, confidential }, state: 'listening' };
      component = mount(Live, { target });
      await settle();
      const sw = target.querySelector<HTMLInputElement>('input[role=switch]')!;
      expect(sw.checked).toBe(confidential);
      sw.click();
      flushSync();
      await settle();
      expect(mocks.setLiveConfidential).toHaveBeenCalledWith(!confidential);
      expect(sw.checked).toBe(confidential);
    });
  }
});
