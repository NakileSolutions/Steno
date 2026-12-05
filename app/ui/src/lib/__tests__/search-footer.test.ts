import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { SearchHit } from '../types';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import { shortDate } from '../format';
import Search from '../../routes/Search.svelte';

const mocks = vi.hoisted(() => ({ search: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  // Every other call answers nothing: the search screen only needs `search`.
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onResync: () => () => {},
  onEvent: () => () => {},
}));

const hit = (meeting: string, started_at: string, kind: SearchHit['kind'], snippet = 'Nova'): SearchHit => ({
  meeting_id: meeting, title: `Réunion ${meeting}`, started_at, kind, snippet, ts: kind === 'segment' ? started_at : null, segment_id: null,
});

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

/** Opens the search screen on `?q=Nova`, answered with `hits`. */
async function show(hits: SearchHit[]) {
  mocks.search.mockResolvedValue(hits);
  router.route = { path: '/search', parts: ['search'], query: { q: 'Nova' } };
  component = mount(Search, { target });
  await settle();
}

const text = () => target.textContent ?? '';

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  location.hash = '#/search?q=Nova';
  mocks.search.mockReset();
  projects.list = [];
  projects.loaded = true;
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
});

describe('search results footer', () => {
  it('spans the oldest to the newest meeting, not the last group to the first', async () => {
    // Relevance order (sentences first, then summaries): the oldest meeting only matched in
    // its summary, so it comes last; the newest one is in the middle.
    await show([
      hit('recent', '2026-11-12T10:00:00+01:00', 'segment'),
      hit('newest', '2026-11-20T14:00:00+01:00', 'segment'),
      hit('middle', '2026-06-15T11:00:00+02:00', 'segment'),
      hit('oldest', '2026-03-03T09:00:00+01:00', 'report'),
    ]);
    const from = shortDate('2026-03-03T09:00:00+01:00');
    const to = shortDate('2026-11-20T14:00:00+01:00');
    expect(text()).toContain(`Dates : ${from} → ${to}`);
  });

  it('says when the sentences reached the limit of hits', async () => {
    const hits = Array.from({ length: 100 }, (_, i) => hit(`m${i % 5}`, '2026-11-20T14:00:00+01:00', 'segment', `Nova ${i}`));
    await show(hits);
    expect(text()).toContain('Seuls les 100 résultats les plus pertinents de chaque type sont affichés');
  });

  it('says nothing about a limit below it', async () => {
    await show([hit('a', '2026-11-20T14:00:00+01:00', 'segment'), hit('a', '2026-11-20T14:00:00+01:00', 'report')]);
    expect(text()).not.toContain('Seuls les');
  });
});
