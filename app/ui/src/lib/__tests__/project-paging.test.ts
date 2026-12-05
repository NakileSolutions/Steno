import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { MeetingFilter, MeetingSummary, ProjectDetail } from '../types';
import { parseHash, router } from '../router.svelte';
import { setLang } from '../i18n.svelte';
import ProjectDetailScreen from '../../routes/ProjectDetail.svelte';

// The project page loads its meetings, and the meetings offered to attach, 100 at a time, with a
// button for older ones instead of silently stopping at the 500 or 100 most recent (#449).

/** Made-up meetings: 250 in project 1, 150 without a project, one every six hours, newest first. */
const meeting = (i: number, projectId: number | null): MeetingSummary =>
  ({
    id: `${projectId ? 'p' : 'free'}-${i + 1}`, title: `${projectId ? 'Project' : 'Loose'} meeting ${i + 1}`,
    started_at: new Date(Date.UTC(2026, 10, 30) - i * 6 * 3_600_000).toISOString(), ended_at: null,
    status: 'done', confidential: false, project_id: projectId, open_actions: 0,
  }) as unknown as MeetingSummary;
const inProject = Array.from({ length: 250 }, (_, i) => meeting(i, 1));
let loose: MeetingSummary[] = [];

function listMeetings(f: MeetingFilter): Promise<MeetingSummary[]> {
  const all = f.projectId ? inProject : f.noProject ? loose : [];
  const from = f.offset ?? 0;
  return Promise.resolve(all.slice(from, from + (f.limit ?? 50)));
}

const mocks = vi.hoisted(() => ({ getProject: vi.fn(), getSettings: vi.fn(), listMeetings: vi.fn() }));
const events = vi.hoisted(() => new Map<string, () => void>());
vi.mock('../api', () => ({
  isTauri: false,
  // Every other call answers nothing (lists are empty).
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => (/^(list|detect)/.test(k) ? [] : null)) }),
  onEvent: (name: string, cb: () => void) => {
    events.set(name, cb);
    return () => events.delete(name);
  },
  onResync: () => () => {},
  openExternal: () => {},
}));

const project = {
  id: 1, name: 'Atelier Pivoine', context: '', template: null, archived: false,
  created_at: '2026-01-05T09:00:00Z', updated_at: null, retention_days: null, files: [], series: [],
} as unknown as ProjectDetail;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

let target: HTMLElement;
let app: ReturnType<typeof mount> | null = null;
const titles = () => [...target.querySelectorAll('.mrow .mlink .title')].map((e) => e.textContent?.trim());
const options = () => [...target.querySelectorAll<HTMLOptionElement>('.attach option')].filter((o) => o.value);
const button = (label: string) => [...target.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent?.trim() === label);

async function open() {
  app = mount(ProjectDetailScreen, { target, props: { id: 1 } });
  await settle();
}

beforeEach(() => {
  setLang('en');
  router.route = parseHash('#/projects/1?tab=meetings');
  loose = Array.from({ length: 150 }, (_, i) => meeting(i, null));
  mocks.getProject.mockResolvedValue(project);
  mocks.getSettings.mockResolvedValue({ privacy: {}, report: {}, agent: {} });
  mocks.listMeetings.mockImplementation(listMeetings);
  events.clear();
  target = document.createElement('div');
  document.body.appendChild(target);
});
afterEach(() => {
  if (app) unmount(app);
  app = null;
  target.remove();
  vi.clearAllMocks();
  setLang('fr');
});

describe('ProjectDetail: meeting paging', () => {
  it('loads the project meetings 100 at a time and reaches the oldest one', async () => {
    await open();
    expect(titles()).toHaveLength(100);
    expect(mocks.listMeetings).toHaveBeenCalledWith({ projectId: 1, limit: 100 });

    button('Show older meetings')!.click();
    await settle();
    expect(titles()).toHaveLength(200);
    expect(mocks.listMeetings).toHaveBeenLastCalledWith({ projectId: 1, limit: 100, offset: 100 });

    button('Show older meetings')!.click();
    await settle();
    expect(titles()).toHaveLength(250);
    expect(titles().at(-1)).toBe('Project meeting 250');
    expect(new Set(titles()).size).toBe(250);
    // The last page was not full: there is nothing older.
    expect(button('Show older meetings')).toBeUndefined();
  });

  it('keeps as many meetings as were shown when the meetings change', async () => {
    await open();
    button('Show older meetings')!.click();
    await settle();
    expect(titles()).toHaveLength(200);

    events.get('steno://meetings')!();
    await new Promise((r) => setTimeout(r, 350));
    await settle();
    expect(titles()).toHaveLength(200);
    expect(mocks.listMeetings).toHaveBeenCalledWith({ projectId: 1, limit: 200 });
    expect(button('Show older meetings')).toBeDefined();
  });

  it('offers older meetings without a project to attach, not only the 100 most recent', async () => {
    await open();
    expect(options()).toHaveLength(100);

    button('Offer older meetings')!.click();
    await settle();
    expect(options()).toHaveLength(150);
    expect(options().at(-1)?.textContent).toContain('Loose meeting 150');
    expect(button('Offer older meetings')).toBeUndefined();
  });

  it('shows no button when every meeting fits in one page', async () => {
    loose = loose.slice(0, 3);
    mocks.listMeetings.mockImplementation((f: MeetingFilter) => (f.projectId ? Promise.resolve(inProject.slice(0, 7)) : listMeetings(f)));
    await open();
    expect(titles()).toHaveLength(7);
    expect(options()).toHaveLength(3);
    expect(button('Show older meetings')).toBeUndefined();
    expect(button('Offer older meetings')).toBeUndefined();
  });
});
