import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting, Request, Segment } from '../types';
import { live } from '../live.svelte';
import Live from '../../routes/Live.svelte';

// Live screen when loading the live meeting fails or races with events (#484).

const bus = vi.hoisted(() => ({
  handlers: new Map<string, (payload: unknown) => void>(),
  resync: new Set<() => void>(),
  getTranscript: vi.fn(),
  getMeeting: vi.fn(),
}));
vi.mock('../api', () => ({
  api: {
    getTranscript: bus.getTranscript,
    getMeeting: bus.getMeeting,
    listProjects: async () => [],
    suggestProject: async () => null,
  },
  onEvent: (name: string, handler: (payload: unknown) => void) => {
    bus.handlers.set(name, handler);
    return () => bus.handlers.delete(name);
  },
  onResync: (cb: () => void) => {
    bus.resync.add(cb);
    return () => bus.resync.delete(cb);
  },
}));

const meeting: Meeting = {
  id: 'synthetic-live', title: 'Synthetic stand-up', title_source: 'user',
  started_at: '2026-01-01T09:00:00Z', ended_at: null, status: 'live', confidential: false,
  agent_provider: null, correlation: 'off', call_app: null, project_id: null,
};
const seg = (id: number, t0: number, text: string): Segment => ({
  id, meeting_id: meeting.id, seq: id, ts: meeting.started_at, t0, t1: t0 + 2,
  channel: 'me', speaker: 'Moi', text, private: false, is_echo: false, request_id: null,
});
const request: Request = {
  id: 'req-synthetic', meeting_id: meeting.id, created_at: '2026-01-01T09:05:00Z', origin: 'text',
  intent: 'search', query: 'Synthetic earlier question', context_seconds: null, tier: 'search', status: 'done',
  started_at: '2026-01-01T09:05:00Z', finished_at: '2026-01-01T09:05:10Z', error: null,
  summary: 'Synthetic answer', answer_md: 'Synthetic answer', tools_used: [],
};
const earlier = seg(1, 10, 'Synthetic sentence said before the window opened');

let component: ReturnType<typeof mount> | undefined;
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}
const button = (name: string) => [...target.querySelectorAll('button')].find((b) => b.textContent?.trim() === name);

async function mountLive() {
  target = document.createElement('div');
  document.body.appendChild(target);
  live.s = { ...live.s, meeting, state: 'listening' };
  component = mount(Live, { target });
  flushSync();
}

beforeEach(() => {
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
  vi.stubGlobal('requestAnimationFrame', () => 0);
  vi.stubGlobal('cancelAnimationFrame', () => {});
  Object.defineProperty(HTMLElement.prototype, 'scrollTo', { value: () => {}, configurable: true });
  bus.getTranscript.mockReset().mockImplementation(async () => [earlier]);
  bus.getMeeting.mockReset().mockImplementation(async () => ({ speakers: [], requests: [request] }));
});
afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target?.remove();
  bus.handlers.clear();
  bus.resync.clear();
  live.s = { ...live.s, meeting: null, state: 'idle' };
  vi.useRealTimers();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollTo');
});

describe('live meeting load', () => {
  it('shows an error with a retry button, then the transcript and requests once the retry succeeds', async () => {
    bus.getTranscript.mockRejectedValueOnce(new Error('database is locked'));
    await mountLive();
    await settle();

    const alert = target.querySelector('.loaderr[role="alert"]');
    expect(alert?.textContent).toContain('database is locked');
    expect(target.textContent).not.toContain(earlier.text);
    const retry = button('Réessayer');
    expect(retry).toBeDefined();

    retry!.click();
    await settle();

    expect(bus.getTranscript).toHaveBeenCalledTimes(2);
    expect(target.querySelector('.loaderr[role="alert"]')).toBeNull();
    expect(target.textContent).toContain(earlier.text);
    expect(target.textContent).toContain(request.query);
  });

  it('retries on its own after a failure', async () => {
    vi.useFakeTimers();
    bus.getTranscript.mockRejectedValueOnce(new Error('database is locked'));
    await mountLive();
    await vi.advanceTimersByTimeAsync(0);
    expect(target.querySelector('.loaderr[role="alert"]')).not.toBeNull();

    await vi.advanceTimersByTimeAsync(5_000);
    flushSync();

    expect(bus.getTranscript).toHaveBeenCalledTimes(2);
    expect(target.querySelector('.loaderr[role="alert"]')).toBeNull();
    expect(target.textContent).toContain(earlier.text);
  });

  it('retries when the event stream comes back', async () => {
    bus.getTranscript.mockRejectedValueOnce(new Error('database is locked'));
    await mountLive();
    await settle();
    expect(target.textContent).not.toContain(earlier.text);

    bus.resync.forEach((cb) => cb());
    await settle();

    expect(target.textContent).toContain(earlier.text);
    expect(target.querySelector('.loaderr[role="alert"]')).toBeNull();
  });

  it('keeps the sentences and requests received while the load is in flight', async () => {
    let answer: (v: Segment[]) => void = () => {};
    bus.getTranscript.mockImplementationOnce(() => new Promise<Segment[]>((r) => (answer = r)));
    await mountLive();
    await settle();

    const fresh = seg(2, 30, 'Synthetic sentence received during the load');
    bus.handlers.get('steno://segment')!(fresh);
    const asked = { ...request, id: 'req-during-load', query: 'Synthetic question during the load' };
    bus.handlers.get('steno://request')!(asked);
    await settle();
    expect(target.textContent).toContain(fresh.text);

    // The snapshot was taken before that sentence.
    answer([earlier]);
    await settle();

    const text = target.textContent ?? '';
    expect(text).toContain(earlier.text);
    expect(text.split(fresh.text)).toHaveLength(2);
    expect(text.indexOf(earlier.text)).toBeLessThan(text.indexOf(fresh.text));
    expect(text).toContain(request.query);
    expect(text).toContain(asked.query);
  });

  it('does not bring back a sentence deleted while the load is in flight', async () => {
    let answer: (v: Segment[]) => void = () => {};
    bus.getTranscript.mockImplementationOnce(() => new Promise<Segment[]>((r) => (answer = r)));
    await mountLive();
    await settle();

    bus.handlers.get('steno://segment_deleted')!({ meeting_id: meeting.id, id: earlier.id });
    answer([earlier]);
    await settle();

    expect(target.textContent).not.toContain(earlier.text);
  });
});
