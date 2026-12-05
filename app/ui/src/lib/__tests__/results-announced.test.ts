import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { MeetingFilter, MeetingSummary, SearchHit } from '../types';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import { i18n } from '../i18n.svelte';
import Search from '../../routes/Search.svelte';
import Meetings from '../../routes/Meetings.svelte';
import CommandPalette from '../components/CommandPalette.svelte';

const mocks = vi.hoisted(() => ({ search: vi.fn(), listMeetings: vi.fn(), listProjects: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  fileBase64: async () => '',
  // Every other call answers nothing: these screens only need the ones above.
  api: new Proxy(
    {},
    { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => (k === 'suggestProjects' ? [] : null)) },
  ),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const hit = (meeting: string, title: string, snippet: string): SearchHit => ({
  meeting_id: meeting, title, started_at: '2026-11-24T10:00:00+01:00', kind: 'segment', snippet, ts: '2026-11-24T10:05:00+01:00', segment_id: null,
});
const summary = (id: string, title: string): MeetingSummary => ({
  id, title, title_source: 'user', started_at: '2026-11-24T10:00:00+01:00', ended_at: '2026-11-24T10:45:00+01:00', status: 'done',
  confidential: false, agent_provider: null, correlation: 'off', call_app: null, project_id: null,
  correlated: false, open_actions: 0, segment_count: 0, snippet: null,
});
const MEETINGS = [summary('synthetic-a', 'Revue Nova'), summary('synthetic-b', 'Point Orion'), summary('synthetic-c', 'Atelier Orion')];

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

/** Lets the pending promises (API answers, debounced searches) settle, then updates the DOM. */
async function settle(ms = 0) {
  if (ms) await new Promise((r) => setTimeout(r, ms));
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

function typeIn(input: HTMLInputElement, text: string) {
  input.value = text;
  input.dispatchEvent(new Event('input', { bubbles: true }));
}

/** The polite live region that announces the results (one per screen; the one that announces
 *  answers to questions, `data-request-status`, is a separate region). */
function status(): HTMLElement {
  const regions = [...target.querySelectorAll<HTMLElement>('[role="status"]:not([data-request-status])')];
  expect(regions).toHaveLength(1);
  return regions[0];
}
const said = () => status().textContent?.trim() ?? '';

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  // jsdom has no modal dialogs.
  HTMLDialogElement.prototype.showModal = function (this: HTMLDialogElement) {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function (this: HTMLDialogElement) {
    this.open = false;
  };
  // Nor layout: the palette scrolls its active option into view.
  Element.prototype.scrollIntoView = () => {};
  for (const m of Object.values(mocks)) m.mockReset();
  mocks.search.mockImplementation(async (q: string) =>
    q === 'Orion' ? [hit('synthetic-b', 'Point Orion', 'Orion'), hit('synthetic-b', 'Point Orion', 'Orion'), hit('synthetic-c', 'Atelier Orion', 'Orion')] : [],
  );
  mocks.listMeetings.mockImplementation(async (f: MeetingFilter) =>
    MEETINGS.filter((m) => !f.query || m.title?.includes(f.query)).filter((m) => !f.openActions || m.open_actions > 0),
  );
  mocks.listProjects.mockResolvedValue([]);
  projects.list = [];
  projects.loaded = true;
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
  i18n.lang = 'fr';
});

describe('Search announces its results', () => {
  beforeEach(() => {
    location.hash = '#/search';
    router.route = { path: '/search', parts: ['search'], query: {} };
  });

  it('says the count once the search answered, and when nothing matched', async () => {
    component = mount(Search, { target });
    await settle();
    expect(status().getAttribute('aria-live') ?? 'polite').toBe('polite');
    expect(said()).toBe('');

    const box = target.querySelector<HTMLInputElement>('input[data-search]')!;
    typeIn(box, 'Orion');
    await settle();
    // Still typing: nothing said yet.
    expect(said()).toBe('');
    await settle(250);
    expect(said()).toBe('3 résultats dans 2 réunions');

    typeIn(box, 'zzz');
    await settle(250);
    expect(said()).toBe('Aucun résultat pour « zzz ».');

    typeIn(box, '');
    await settle(250);
    expect(said()).toBe('');
  });

  it('is translated in English', async () => {
    i18n.lang = 'en';
    component = mount(Search, { target });
    await settle();
    const box = target.querySelector<HTMLInputElement>('input[data-search]')!;
    typeIn(box, 'Orion');
    await settle(250);
    expect(said()).toBe('3 results in 2 meetings');
    typeIn(box, 'zzz');
    await settle(250);
    expect(said()).toBe('No results for “zzz”.');
  });
});

describe('the Meetings list announces search and filter results', () => {
  beforeEach(() => {
    location.hash = '#/meetings';
    router.route = { path: '/meetings', parts: ['meetings'], query: {} };
  });

  it('says nothing for the plain list, then the count after a search or a filter', async () => {
    component = mount(Meetings, { target });
    await settle();
    expect(said()).toBe('');

    const box = target.querySelector<HTMLInputElement>('input[data-search]')!;
    typeIn(box, 'Orion');
    await settle();
    expect(said()).toBe('');
    await settle(250);
    expect(said()).toBe('2 réunions trouvées');

    typeIn(box, 'Nova');
    await settle(250);
    expect(said()).toBe('1 réunion trouvée');

    typeIn(box, '');
    await settle(250);
    expect(said()).toBe('');

    target.querySelector<HTMLButtonElement>('button[aria-controls="mfilters"]')!.click();
    await settle();
    const open = [...target.querySelectorAll<HTMLLabelElement>('label.check')].find((l) => l.textContent?.includes('Avec des actions ouvertes'))!;
    open.querySelector('input')!.click();
    await settle();
    expect(said()).toBe('Aucune réunion ne correspond.');
  });

  it('is translated in English', async () => {
    i18n.lang = 'en';
    component = mount(Meetings, { target });
    await settle();
    const box = target.querySelector<HTMLInputElement>('input[data-search]')!;
    typeIn(box, 'Orion');
    await settle(250);
    expect(said()).toBe('2 meetings found');
    typeIn(box, 'Nova');
    await settle(250);
    expect(said()).toBe('1 meeting found');
    typeIn(box, 'zzz');
    await settle(250);
    expect(said()).toBe('No matching meetings.');
  });
});

describe('the command palette announces its results', () => {
  it('says the count once typing paused, and when nothing matched', async () => {
    component = mount(CommandPalette, { target, props: { open: true } });
    await settle();
    // Just opened: the default list is not announced.
    expect(said()).toBe('');

    const box = target.querySelector<HTMLInputElement>('input[role="combobox"]')!;
    typeIn(box, 'Revue Nova');
    await settle();
    // Results change on every keystroke: nothing said while typing.
    expect(said()).toBe('');
    await settle(700);
    expect(said()).toBe('1 résultat');

    typeIn(box, 'zzzintrouvable');
    await settle(700);
    // Only "Ask Sténo" and "Search everywhere" are left: no meeting nor command matches.
    expect(said()).toBe('Aucun résultat pour « zzzintrouvable ».');
  });

  it('is translated in English', async () => {
    i18n.lang = 'en';
    component = mount(CommandPalette, { target, props: { open: true } });
    await settle();
    const box = target.querySelector<HTMLInputElement>('input[role="combobox"]')!;
    typeIn(box, 'Revue Nova');
    await settle(700);
    expect(said()).toBe('1 result');
    typeIn(box, 'zzzintrouvable');
    await settle(700);
    expect(said()).toBe('No results for “zzzintrouvable”.');
  });
});
