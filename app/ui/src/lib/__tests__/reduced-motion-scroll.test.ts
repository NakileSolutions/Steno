import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting, Request, Segment } from '../types';
import { live } from '../live.svelte';
import { scrollBehavior } from '../ui.svelte';
import Live from '../../routes/Live.svelte';
import RequestCard from '../components/RequestCard.svelte';

const bus = vi.hoisted(() => ({ handlers: new Map<string, (payload: unknown) => void>() }));
vi.mock('../api', () => ({
  isTauri: false,
  openExternal: async () => {},
  api: new Proxy({}, {
    get: (_, k: string) => (k === 'getMeeting' ? async () => ({ speakers: [], requests: [] }) : async () => (k === 'getTranscript' || k === 'listProjects' ? [] : null)),
  }),
  onEvent: (name: string, handler: (payload: unknown) => void) => {
    bus.handlers.set(name, handler);
    return () => bus.handlers.delete(name);
  },
  onResync: () => () => {},
}));

const meeting: Meeting = {
  id: 'synthetic-meeting', title: 'Point synthétique', title_source: 'user',
  started_at: '2026-01-01T00:00:00Z', ended_at: null, status: 'live', confidential: false,
  agent_provider: null, correlation: 'off', call_app: null, project_id: null,
};
const segment = (id: number): Segment => ({
  id, meeting_id: meeting.id, seq: id, ts: meeting.started_at, t0: id * 5, t1: id * 5 + 3,
  channel: 'them', speaker: 'Eux', text: `Phrase synthétique ${id}`, private: false, is_echo: false, request_id: null,
});
const request: Request = {
  id: 'req-synthetic-1', meeting_id: meeting.id, created_at: '2026-01-01T00:05:00Z', origin: 'voice',
  intent: 'search', query: 'Où en est le ticket NOVA-12 ?', context_seconds: 30, tier: 'search', status: 'done',
  started_at: '2026-01-01T00:05:01Z', finished_at: '2026-01-01T00:05:09Z', error: null,
  summary: 'En revue.', answer_md: 'En revue.', tools_used: [],
};

let reduced = false;
let scrolls: (ScrollToOptions | ScrollIntoViewOptions | boolean | undefined)[] = [];
let component: ReturnType<typeof mount> | undefined;
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 4; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

beforeEach(() => {
  reduced = false;
  scrolls = [];
  vi.stubGlobal('matchMedia', (q: string) => ({
    matches: q.includes('reduce') && reduced, addEventListener: () => {}, removeEventListener: () => {},
  }));
  vi.stubGlobal('requestAnimationFrame', () => 0);
  vi.stubGlobal('cancelAnimationFrame', () => {});
  Object.defineProperty(HTMLElement.prototype, 'scrollTo', {
    value: (o?: ScrollToOptions) => scrolls.push(o), configurable: true,
  });
  Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', {
    value: (o?: ScrollIntoViewOptions | boolean) => scrolls.push(o), configurable: true,
  });
  target = document.createElement('div');
  document.body.appendChild(target);
});
afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target.remove();
  bus.handlers.clear();
  live.s = { ...live.s, meeting: null, state: 'idle' };
  vi.unstubAllGlobals();
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollTo');
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollIntoView');
});

describe('scrollBehavior', () => {
  it('is smooth by default and a jump when the system asks for reduced motion', () => {
    expect(scrollBehavior()).toBe('smooth');
    reduced = true;
    expect(scrollBehavior()).toBe('auto');
  });
});

describe('scrolls requested from script follow the reduced-motion preference', () => {
  for (const reduce of [false, true]) {
    const expected = reduce ? 'auto' : 'smooth';

    it(`the live transcript follows a new sentence with behavior "${expected}"`, async () => {
      reduced = reduce;
      live.s = { ...live.s, meeting, state: 'listening' };
      component = mount(Live, { target });
      await settle();
      scrolls = [];
      bus.handlers.get('steno://segment')?.(segment(1));
      await settle();
      expect(scrolls).toEqual([expect.objectContaining({ behavior: expected })]);
    });

    it(`a focused request card scrolls into view with behavior "${expected}"`, async () => {
      reduced = reduce;
      component = mount(RequestCard, { target, props: { req: request, focused: true } });
      await settle();
      expect(scrolls).toEqual([expect.objectContaining({ block: 'center', behavior: expected })]);
    });
  }
});
