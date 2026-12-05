import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting, ProjectDetail, Request } from '../types';
import { live } from '../live.svelte';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import { toasts } from '../ui.svelte';
import Live from '../../routes/Live.svelte';
import Search from '../../routes/Search.svelte';
import ProjectPage from '../../routes/ProjectDetail.svelte';

// A question is sent once, however many times Enter or the button is pressed before the core
// answers (issue #458): each call queues an agent run.

const mocks = vi.hoisted(() => ({ ask: vi.fn(), askHistory: vi.fn(), getProject: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  openExternal: () => {},
  // Every other call answers an empty list (or nothing for single objects).
  api: new Proxy(
    {},
    {
      get: (_, k: string) =>
        k in mocks
          ? mocks[k as keyof typeof mocks]
          : async () =>
              k === 'getSettings' ? {}
              : k === 'getMeeting' ? { speakers: [], requests: [] }
              : ['projectBrief', 'liveState', 'suggestProject'].includes(k) ? null
              : [],
    },
  ),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const meeting: Meeting = {
  id: 'synthetic-meeting', title: 'Synthetic meeting', title_source: 'user',
  started_at: '2026-01-01T00:00:00Z', ended_at: null, status: 'live', confidential: false,
  agent_provider: null, correlation: 'off', call_app: null, project_id: null,
};
const request = (query: string): Request => ({
  id: 'synthetic-request', meeting_id: meeting.id, created_at: '2026-01-01T00:01:00Z', origin: 'text', intent: 'search',
  query, context_seconds: null, tier: 'quick', status: 'queued', started_at: null, finished_at: null, error: null,
  summary: null, answer_md: null, tools_used: [],
});

/** A call held open until the test settles it. */
type Pending = { resolve: (r: Request) => void; reject: (e: unknown) => void };
let pending: Pending[] = [];
const held = () => new Promise<Request>((resolve, reject) => pending.push({ resolve, reject }));

let component: ReturnType<typeof mount> | undefined;
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

function typeIn(input: HTMLInputElement, text: string) {
  input.value = text;
  input.dispatchEvent(new Event('input', { bubbles: true }));
  flushSync();
}

beforeEach(() => {
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
  vi.stubGlobal('requestAnimationFrame', () => 0);
  vi.stubGlobal('cancelAnimationFrame', () => {});
  Object.defineProperty(HTMLElement.prototype, 'scrollTo', { value: () => {}, configurable: true });
  target = document.createElement('div');
  document.body.appendChild(target);
  pending = [];
  for (const m of [mocks.ask, mocks.askHistory, mocks.getProject]) m.mockReset();
  mocks.ask.mockImplementation(held);
  mocks.askHistory.mockImplementation(held);
  toasts.list = [];
  projects.list = [];
  projects.loaded = true;
});

afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target.remove();
  live.s = { ...live.s, meeting: null, state: 'idle' };
  vi.unstubAllGlobals();
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollTo');
});

/** Each screen: how to mount it, its question box and its send button. */
const screens = [
  {
    name: 'the Live screen',
    api: () => mocks.ask,
    mount: () => {
      live.s = { ...live.s, meeting, state: 'listening' };
      return mount(Live, { target });
    },
    input: () => target.querySelector<HTMLInputElement>('#live-ask')!,
    button: () => target.querySelector<HTMLFormElement>('form.ask')!.querySelector<HTMLButtonElement>('button')!,
    // Enter in the box submits the form.
    send: () => target.querySelector<HTMLFormElement>('form.ask')!.requestSubmit(),
    clearsOnSuccess: true,
  },
  {
    name: 'Search',
    api: () => mocks.askHistory,
    mount: () => {
      location.hash = '#/search';
      router.route = { path: '/search', parts: ['search'], query: {} };
      return mount(Search, { target });
    },
    input: () => target.querySelector<HTMLInputElement>('input[data-search]')!,
    button: () => target.querySelector<HTMLButtonElement>('button.aibtn')!,
    send: () => target.querySelector<HTMLButtonElement>('button.aibtn')!.click(),
    clearsOnSuccess: false,
  },
  {
    name: 'the project page',
    api: () => mocks.askHistory,
    mount: () => {
      mocks.getProject.mockResolvedValue({
        id: 7, name: 'Synthetic Nova', context: '', template: null, archived: false, created_at: '2026-11-01T09:00:00Z',
        updated_at: null, files: [], doc_chars: 0, doc_limit: 100_000,
        status: { markdown: '', updated_at: null, context_proposal: null, stale: false }, status_job: null, check_job: null,
      } as unknown as ProjectDetail);
      router.route = { path: '/projects/7', parts: ['projects', '7'], query: { tab: 'status' } };
      return mount(ProjectPage, { target, props: { id: 7 } });
    },
    input: () => target.querySelector<HTMLFormElement>('form.ask')!.querySelector<HTMLInputElement>('input')!,
    button: () => target.querySelector<HTMLFormElement>('form.ask')!.querySelector<HTMLButtonElement>('button[type=submit]')!,
    send: () => target.querySelector<HTMLFormElement>('form.ask')!.requestSubmit(),
    clearsOnSuccess: false,
  },
];

for (const s of screens) {
  describe(`a question on ${s.name}`, () => {
    async function ready() {
      component = s.mount();
      await settle();
      typeIn(s.input(), 'Qu’a-t-on décidé pour l’export ?');
      expect(s.button().disabled).toBe(false);
    }

    it('is sent once when submitted twice before the core answers', async () => {
      await ready();
      s.send();
      s.send();
      await settle();
      expect(s.api()).toHaveBeenCalledTimes(1);
      expect(s.button().disabled).toBe(true);

      pending[0].resolve(request('Qu’a-t-on décidé pour l’export ?'));
      await settle();
      expect(s.input().value).toBe(s.clearsOnSuccess ? '' : 'Qu’a-t-on décidé pour l’export ?');
      if (!s.clearsOnSuccess) expect(s.button().disabled).toBe(false);
    });

    it('gives the button back after an error, with the question kept for a retry', async () => {
      await ready();
      s.send();
      await settle();
      expect(s.button().disabled).toBe(true);

      pending[0].reject(new Error('core unreachable'));
      await settle();
      expect(s.input().value).toBe('Qu’a-t-on décidé pour l’export ?');
      expect(s.button().disabled).toBe(false);
      expect(toasts.list).toHaveLength(1);

      s.send();
      await settle();
      expect(s.api()).toHaveBeenCalledTimes(2);
    });
  });
}
