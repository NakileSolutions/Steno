import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting } from '../types';
import { live } from '../live.svelte';
import Live from '../../routes/Live.svelte';
import Tray from '../../routes/Tray.svelte';

const core = vi.hoisted(() => ({ setLiveConfidential: async (_on: boolean): Promise<void> => {} }));
vi.mock('../api', () => ({
  api: {
    getTranscript: async () => [],
    getMeeting: async () => ({ speakers: [], requests: [] }),
    listProjects: async () => [],
    suggestProject: async () => null,
    recentRequests: async () => [],
    setLiveConfidential: (on: boolean) => core.setLiveConfidential(on),
  },
  onEvent: () => () => {},
  onResync: () => () => {},
  openMain: () => {},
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
});
afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target?.remove();
  core.setLiveConfidential = async () => {};
  live.s = { ...live.s, meeting: null, state: 'idle' };
  vi.unstubAllGlobals();
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollTo');
});

const settle = async () => {
  await new Promise((r) => setTimeout(r, 0));
  await tick();
};

describe('confidential switch', () => {
  async function mountView(view: 'live' | 'tray', confidential: boolean) {
    target = document.createElement('div');
    document.body.appendChild(target);
    live.s = { ...live.s, meeting: { ...meeting, confidential }, state: 'listening' };
    component = mount(view === 'live' ? Live : Tray, { target });
    flushSync();
    await tick();
    await tick();
    const input = target.querySelector<HTMLInputElement>('input.switch[role="switch"]');
    expect(input).not.toBeNull();
    return input!;
  }

  for (const view of ['live', 'tray'] as const) {
    for (const confidential of [true, false]) {
      it(`${view} shows the real state again when the core refuses to turn confidentiality ${confidential ? 'off' : 'on'}`, async () => {
        const calls: boolean[] = [];
        core.setLiveConfidential = async (on) => {
          calls.push(on);
          throw new Error('refused');
        };
        const input = await mountView(view, confidential);
        expect(input.checked).toBe(confidential);
        input.click();
        expect(calls).toEqual([!confidential]);
        await settle();
        expect(input.checked).toBe(confidential);
      });
    }

    it(`${view} keeps the new position when the core accepts the change`, async () => {
      core.setLiveConfidential = async (on) => {
        live.s = { ...live.s, meeting: { ...meeting, confidential: on } };
      };
      const input = await mountView(view, false);
      input.click();
      await settle();
      expect(input.checked).toBe(true);
    });
  }
});
