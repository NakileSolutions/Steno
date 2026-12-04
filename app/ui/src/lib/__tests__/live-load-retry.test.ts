import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting, Segment } from '../types';
import { live } from '../live.svelte';
import { toasts } from '../ui.svelte';
import Live from '../../routes/Live.svelte';

const mocks = vi.hoisted(() => ({ getTranscript: vi.fn() }));
const handlers = vi.hoisted(() => new Map<string, (payload: unknown) => void>());
vi.mock('../api', () => ({
  api: {
    getTranscript: (...args: unknown[]) => mocks.getTranscript(...args),
    getMeeting: async () => ({ speakers: [], requests: [] }),
    listProjects: async () => [],
    suggestProject: async () => null,
  },
  onEvent: (name: string, fn: (payload: unknown) => void) => {
    handlers.set(name, fn);
    return () => handlers.delete(name);
  },
}));

const meeting: Meeting = {
  id: 'synthetic-meeting', title: 'Synthetic meeting', title_source: 'user',
  started_at: '2026-01-01T00:00:00Z', ended_at: null, status: 'live', confidential: false,
  agent_provider: null, correlation: 'off', call_app: null, project_id: null,
};
const segment: Segment = {
  id: 9, meeting_id: meeting.id, seq: 1, ts: meeting.started_at, t0: 20, t1: 22,
  channel: 'me', speaker: 'Moi', text: 'Synthetic retried sentence', private: false,
  is_echo: false, request_id: null,
};

let component: ReturnType<typeof mount> | undefined;
let target: HTMLElement;
let now = 1_000_000;
beforeEach(() => {
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
  vi.stubGlobal('requestAnimationFrame', () => 0);
  vi.stubGlobal('cancelAnimationFrame', () => {});
  Object.defineProperty(HTMLElement.prototype, 'scrollTo', { value: () => {}, configurable: true });
  vi.spyOn(Date, 'now').mockImplementation(() => now);
  mocks.getTranscript.mockReset();
  toasts.list = [];
  handlers.clear();
});
afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target?.remove();
  live.s = { ...live.s, meeting: null, state: 'idle' };
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollTo');
});

describe('live transcript load', () => {
  it('retries a failed transcript load on the next live update', async () => {
    mocks.getTranscript.mockRejectedValueOnce(new Error('synthetic load failure')).mockResolvedValue([segment]);
    target = document.createElement('div');
    document.body.appendChild(target);
    live.s = { ...live.s, meeting, state: 'listening' };
    component = mount(Live, { target });
    flushSync();
    await tick();
    await tick();
    expect(mocks.getTranscript).toHaveBeenCalledTimes(1);

    // Later live update, after the retry delay: the load must run again and show the sentences.
    now += 5000;
    live.s = { ...live.s };
    flushSync();
    await tick();
    await tick();
    expect(target.textContent, 'Synthetic retried sentence must be shown after the retry').toContain('Synthetic retried sentence');
    expect(mocks.getTranscript).toHaveBeenCalledTimes(2);
  });

  it('starts a new meeting retry series without inheriting the previous meeting delay', async () => {
    const nextMeeting: Meeting = { ...meeting, id: 'synthetic-next-meeting', title: 'Next synthetic meeting' };
    mocks.getTranscript
      .mockRejectedValueOnce(new Error('first meeting load failure'))
      .mockRejectedValueOnce(new Error('next meeting load failure'));
    target = document.createElement('div');
    document.body.appendChild(target);
    live.s = { ...live.s, meeting, state: 'listening' };
    component = mount(Live, { target });
    flushSync();
    await tick();
    await tick();
    expect(mocks.getTranscript).toHaveBeenCalledTimes(1);

    live.s = { ...live.s, meeting: nextMeeting };
    flushSync();
    await tick();
    await tick();
    expect(mocks.getTranscript).toHaveBeenCalledTimes(2);
    expect(toasts.list.map((item) => item.text)).toEqual([
      'first meeting load failure',
      'next meeting load failure',
    ]);
  });

  it('keeps a sentence received while the snapshot is still loading', async () => {
    let resolveSnapshot: (segs: Segment[]) => void = () => {};
    const earlier: Segment = { ...segment, id: 8, t0: 10, t1: 12, text: 'Synthetic earlier sentence' };
    mocks.getTranscript.mockReturnValueOnce(new Promise<Segment[]>((resolve) => (resolveSnapshot = resolve)));
    target = document.createElement('div');
    document.body.appendChild(target);
    live.s = { ...live.s, meeting, state: 'listening' };
    component = mount(Live, { target });
    flushSync();
    await tick();

    // Arrives while get_transcript is pending: the snapshot below was taken before it.
    handlers.get('steno://segment')?.(segment);
    await tick();
    resolveSnapshot([earlier]);
    await tick();
    await tick();
    expect(target.textContent).toContain('Synthetic earlier sentence');
    expect(target.textContent).toContain('Synthetic retried sentence');
  });
});
