import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting, MeetingFilter, MeetingSummary, ProjectSummary, Upcoming } from '../types';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import { toasts } from '../ui.svelte';
import Meetings from '../../routes/Meetings.svelte';

const mocks = vi.hoisted(() => ({ listMeetings: vi.fn(), upcoming: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  // Every other call answers nothing: the list only needs `listMeetings` and `upcoming`.
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onResync: () => () => {},
  onEvent: () => () => {},
}));

const HOUR = 3_600_000;
const at = (offsetMs: number) => new Date(Date.now() + offsetMs).toISOString();

function meeting(id: string, title: string, startedAt: string, status: Meeting['status'], projectId: number | null = null): MeetingSummary {
  return {
    id, title, title_source: 'user', started_at: startedAt, ended_at: status === 'planned' ? null : startedAt, status,
    confidential: false, agent_provider: null, correlation: 'off', call_app: null, project_id: projectId,
    correlated: false, open_actions: 0, segment_count: 0, snippet: null,
  };
}
const project = (id: number, name: string): ProjectSummary =>
  ({ id, name, archived: false, meeting_count: 0, open_actions: 0, last_meeting_at: null, next_meeting_at: null }) as ProjectSummary;

// A meeting held yesterday, one planned three days ago that never started, one planned in two hours.
const held = meeting('held', 'Revue des maquettes', at(-26 * HOUR), 'done');
const missed = meeting('missed', 'Point fournisseur annulé', at(-72 * HOUR), 'planned', 1);
const soon = meeting('soon', 'Atelier Hirondelle', at(2 * HOUR), 'planned', 1);

let list: MeetingSummary[] = [];
let target: HTMLElement;
let component: ReturnType<typeof mount> | null = null;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

/** Titles of the rows in the day groups (not in « À venir »). */
const dayRows = () => [...target.querySelectorAll('.mrow .title')].map((e) => e.textContent?.trim());
const upcomingRows = () => [...target.querySelectorAll('.upcoming .mitem .title')].map((e) => e.textContent?.trim());
const row = (title: string) => [...target.querySelectorAll<HTMLElement>('.mrow')].find((r) => r.querySelector('.title')?.textContent?.trim() === title)!;

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  location.hash = '#/meetings';
  router.route = { path: '/meetings', parts: ['meetings'], query: {} };
  toasts.list = [];
  projects.list = [project(1, 'Hirondelle')];
  projects.loaded = true;
  list = [soon, held, missed];
  mocks.listMeetings.mockReset();
  mocks.listMeetings.mockImplementation(async (f: MeetingFilter) => (f.projectId ? list.filter((m) => m.project_id === f.projectId) : list));
  mocks.upcoming.mockReset();
  // Like the core: the planned meetings of the last 24 hours onward.
  mocks.upcoming.mockImplementation(
    async (): Promise<Upcoming> => ({
      planned: list.filter((m) => m.status === 'planned' && Date.parse(m.started_at) >= Date.now() - 24 * HOUR),
      events: [],
      calendar: 'granted',
    }),
  );
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
});

async function selectProject(id: string) {
  target.querySelector<HTMLButtonElement>('[aria-controls="mfilters"]')!.click();
  await settle();
  const select = target.querySelector<HTMLSelectElement>('select[aria-label="Projet"]')!;
  select.value = id;
  select.dispatchEvent(new Event('change', { bubbles: true }));
  await settle();
}

describe('a planned meeting that never started', () => {
  it('stays listed once it is more than a day old, marked as not started', async () => {
    component = mount(Meetings, { target });
    await settle();

    expect(upcomingRows()).toEqual(['Atelier Hirondelle']);
    // Listed once: the upcoming one only under « À venir », the missed one in its day.
    expect(dayRows()).toEqual(['Revue des maquettes', 'Point fournisseur annulé']);
    const r = row('Point fournisseur annulé');
    expect(r.querySelector('.meta')?.textContent).toContain('Prévue, non démarrée');
    // It never took place: no duration, and no checkbox (bulk deletion leaves planned meetings out).
    expect(r.querySelector('.tnum')).toBeNull();
    expect(r.querySelector('input.pick')).toBeNull();
    expect(r.querySelector('a.mitem')?.getAttribute('href')).toContain('/meetings/missed');
  });

  it('shows the planned meetings that match an active filter', async () => {
    component = mount(Meetings, { target });
    await settle();
    await selectProject('1');

    expect(target.querySelector('.upcoming')).toBeNull();
    expect(dayRows()).toEqual(['Atelier Hirondelle', 'Point fournisseur annulé']);
    expect(row('Atelier Hirondelle').querySelector('.meta')?.textContent).toContain('Prévue');
    expect(row('Atelier Hirondelle').querySelector('.meta')?.textContent).not.toContain('non démarrée');
    expect(target.querySelector('.mlist .empty')).toBeNull();
  });

  it('shows the empty message when a filter matches nothing', async () => {
    list = [held];
    component = mount(Meetings, { target });
    await settle();
    await selectProject('1');

    expect(dayRows()).toEqual([]);
    expect(target.querySelector('.mlist .empty')?.textContent).toContain('Aucune réunion ne correspond.');
  });
});
