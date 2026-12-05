import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ProjectSummary, SearchHit } from '../types';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import { toasts } from '../ui.svelte';
import Search from '../../routes/Search.svelte';

const mocks = vi.hoisted(() => ({ search: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  // Every other call answers nothing: the search screen only needs `search`.
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onResync: () => () => {},
  onEvent: () => () => {},
}));

/** One `search` call held open until the test answers it, so answers can come back out of order. */
type Pending = { q: string; scope: number | undefined; resolve: (h: SearchHit[]) => void; reject: (e: unknown) => void };
let pending: Pending[] = [];

const hit = (meeting: string, title: string, snippet: string): SearchHit => ({
  meeting_id: meeting, title, started_at: '2026-11-24T10:00:00+01:00', kind: 'segment', snippet, ts: '2026-11-24T10:05:00+01:00', segment_id: null,
});
const project = (id: number, name: string): ProjectSummary =>
  ({ id, name, archived: false, meeting_count: 2, open_actions: 0, last_meeting_at: null, next_meeting_at: null }) as ProjectSummary;

let components: ReturnType<typeof mount>[] = [];
let target: HTMLElement;

/** Lets the pending promises (API answers, debounced search) settle, then updates the DOM. */
async function settle(ms = 0) {
  if (ms) await new Promise((r) => setTimeout(r, ms));
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

/** Types in the search box and waits for the debounced search to start. */
async function type(text: string) {
  const box = target.querySelector<HTMLInputElement>('input[data-search]')!;
  box.value = text;
  box.dispatchEvent(new Event('input', { bubbles: true }));
  await settle(250);
}

const titles = () => [...target.querySelectorAll('.gtitle .ellipsis')].map((e) => e.textContent?.trim());
const count = () => target.querySelector('.count')?.textContent?.trim();

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  location.hash = '#/search';
  router.route = { path: '/search', parts: ['search'], query: {} };
  pending = [];
  mocks.search.mockReset();
  mocks.search.mockImplementation(
    (q: string, scope?: number) => new Promise<SearchHit[]>((resolve, reject) => pending.push({ q, scope, resolve, reject })),
  );
  toasts.list = [];
  projects.list = [];
  projects.loaded = true;
});

afterEach(async () => {
  for (const c of components) await unmount(c);
  components = [];
  target.remove();
});

describe('an older search answering after a newer one', () => {
  it('keeps the hits of the last query typed', async () => {
    components.push(mount(Search, { target }));
    await settle();
    await type('deploi');
    await type('deploiement Nova');
    expect(pending.map((p) => p.q)).toEqual(['deploi', 'deploiement Nova']);

    // The longer query answers first, the short prefix (many matches) last.
    pending[1].resolve([hit('synthetic-a', 'Revue Nova', 'le deploiement Nova est prêt')]);
    await settle();
    pending[0].resolve([
      hit('synthetic-b', 'Point Orion', 'deploi'),
      hit('synthetic-c', 'Atelier Orion', 'deploi'),
    ]);
    await settle();

    expect(titles()).toEqual(['Revue Nova']);
    expect(count()).toBe('1 résultat dans 1 réunion');
  });

  it('keeps the hits of the project picked after typing', async () => {
    projects.list = [project(7, 'Nova')];
    components.push(mount(Search, { target }));
    await settle();
    await type('Nova');
    const select = target.querySelector<HTMLSelectElement>('select.projsel')!;
    select.value = '7';
    select.dispatchEvent(new Event('change', { bubbles: true }));
    await settle();
    expect(pending.map((p) => p.scope)).toEqual([undefined, 7]);

    pending[1].resolve([hit('synthetic-a', 'Revue Nova', 'Nova')]);
    await settle();
    pending[0].resolve([hit('synthetic-a', 'Revue Nova', 'Nova'), hit('synthetic-b', 'Point Orion', 'Nova')]);
    await settle();

    expect(titles()).toEqual(['Revue Nova']);
  });

  it('keeps the box empty when it was cleared while a search was running', async () => {
    components.push(mount(Search, { target }));
    await settle();
    await type('Nova');
    await type('');
    pending[0].resolve([hit('synthetic-a', 'Revue Nova', 'Nova')]);
    await settle();

    expect(titles()).toEqual([]);
    expect(count()).toBeUndefined();
  });

  it('shows no error for a search that was replaced', async () => {
    components.push(mount(Search, { target }));
    await settle();
    await type('deploi');
    await type('deploiement Nova');

    pending[1].resolve([hit('synthetic-a', 'Revue Nova', 'le deploiement Nova est prêt')]);
    await settle();
    pending[0].reject(new Error('search timed out'));
    await settle();

    expect(toasts.list).toEqual([]);
    expect(titles()).toEqual(['Revue Nova']);
  });
});
