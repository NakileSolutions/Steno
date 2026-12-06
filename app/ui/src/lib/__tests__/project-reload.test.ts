import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { MeetingSummary, ProjectDetail } from '../types';
import { router } from '../router.svelte';
import { toasts } from '../ui.svelte';
import ProjectPage from '../../routes/ProjectDetail.svelte';

// The project page reloads only for events that concern it, and then only what meetings and
// reports change; it coalesces bursts of events into one reload, and keeps the page it shows when a
// background reload fails (issue #467).

const mocks = vi.hoisted(() => ({
  calls: [] as string[],
  getProject: vi.fn(),
  listMeetings: vi.fn(),
  listReportTemplates: vi.fn(),
  listActions: vi.fn(),
  handlers: new Map<string, Set<(p: unknown) => void>>(),
}));
vi.mock('../api', () => ({
  isTauri: true,
  openExternal: () => {},
  // Counts every call; every other call answers an empty list (or nothing for the settings).
  api: new Proxy(
    {},
    {
      get: (_, k: string) =>
        (...args: unknown[]) => {
          mocks.calls.push(k);
          if (k in mocks) return (mocks[k as keyof typeof mocks] as (...a: unknown[]) => unknown)(...args);
          return Promise.resolve(k === 'getSettings' ? {} : k === 'projectBrief' || k === 'liveState' ? null : []);
        },
    },
  ),
  onEvent: (name: string, f: (p: unknown) => void) => {
    const set = mocks.handlers.get(name) ?? new Set();
    set.add(f);
    mocks.handlers.set(name, set);
    return () => set.delete(f);
  },
  onResync: () => () => {},
}));

const project = {
  id: 7, name: 'Synthetic Nova', context: '', template: null, archived: false, created_at: '2026-11-01T09:00:00Z', updated_at: null,
  files: [], doc_chars: 0, doc_limit: 100_000, status: null, status_job: null, check_job: null,
} as unknown as ProjectDetail;
const ours = { id: 'synthetic-ours', title: 'Revue Nova', status: 'done', started_at: '2026-11-24T10:00:00+01:00', project_id: 7 } as unknown as MeetingSummary;

let components: ReturnType<typeof mount>[] = [];
let target: HTMLElement;

async function settle(ms = 0) {
  await new Promise((r) => setTimeout(r, ms));
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

/** Longer than the reload delay: a coalesced reload has run once this resolves. */
const afterReloadDelay = () => settle(400);

function open(tab: string) {
  router.route = { path: '/projects/7', parts: ['projects', '7'], query: { tab } };
  components.push(mount(ProjectPage, { target, props: { id: 7 } }));
  flushSync();
}

function emit(name: string, payload: unknown) {
  for (const f of mocks.handlers.get(name) ?? []) f(payload);
}

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  mocks.handlers.clear();
  mocks.calls.length = 0;
  for (const m of [mocks.getProject, mocks.listMeetings, mocks.listReportTemplates, mocks.listActions]) m.mockReset();
  mocks.getProject.mockImplementation(async () => structuredClone(project));
  mocks.listMeetings.mockImplementation(async (q: { projectId?: number }) => (q.projectId === 7 ? [structuredClone(ours)] : []));
  mocks.listReportTemplates.mockResolvedValue([]);
  mocks.listActions.mockResolvedValue([]);
  toasts.list = [];
});

afterEach(async () => {
  for (const c of components) await unmount(c);
  components = [];
  target.remove();
});

describe('project page reloads', () => {
  it('makes no call for the reports of another project’s meetings', async () => {
    open('meetings');
    await settle();
    expect(target.querySelector('h1')?.textContent).toBe('Synthetic Nova');
    mocks.calls.length = 0;

    for (let v = 1; v <= 3; v++) emit('steno://report', { meeting_id: 'synthetic-elsewhere', version: v });
    await afterReloadDelay();
    expect(mocks.calls).toEqual([]);
  });

  it('reloads once for a burst of events about the project', async () => {
    open('meetings');
    await settle();
    mocks.calls.length = 0;

    emit('steno://report', { meeting_id: ours.id, version: 2 });
    emit('steno://meetings', null);
    emit('steno://meetings', null);
    emit('steno://report', { meeting_id: ours.id, version: 3 });
    await afterReloadDelay();
    expect(mocks.calls.filter((k) => k === 'getProject')).toHaveLength(1);
  });

  it('does not read settings, templates, repositories or connectors again on an event', async () => {
    open('reports');
    await settle();
    mocks.calls.length = 0;

    emit('steno://meetings', null);
    emit('steno://report', { meeting_id: ours.id, version: 2 });
    await afterReloadDelay();
    expect(mocks.calls).toContain('getProject');
    expect(mocks.calls).toContain('listProjectReports');
    for (const k of ['getSettings', 'listReportTemplates', 'listRepos', 'listConnectors']) expect(mocks.calls).not.toContain(k);
  });

  it('reads them again when the Settings tab opens, without reloading the project', async () => {
    open('meetings');
    await settle();
    expect(mocks.calls).toContain('getSettings');
    mocks.calls.length = 0;

    router.route = { ...router.route, query: { tab: 'settings' } };
    await settle();
    for (const k of ['getSettings', 'listReportTemplates', 'listRepos', 'listConnectors']) expect(mocks.calls).toContain(k);
    expect(mocks.calls).not.toContain('getProject');
    expect(mocks.calls).not.toContain('listProjectReports');
  });

  it('keeps the page and shows a toast when the settings cannot be read', async () => {
    mocks.listReportTemplates.mockRejectedValueOnce(new Error('Les modèles sont illisibles.'));
    open('meetings');
    await settle();
    expect(target.querySelector('h1')?.textContent).toBe('Synthetic Nova');
    expect(toasts.list.map((x) => x.text)).toContain('Les modèles sont illisibles.');
  });

  it('keeps the page and shows a toast when a background reload fails', async () => {
    open('meetings');
    await settle();
    expect(target.querySelector('h1')?.textContent).toBe('Synthetic Nova');

    mocks.listActions.mockRejectedValueOnce(new Error('Le cœur ne répond pas.'));
    emit('steno://meetings', null);
    await afterReloadDelay();
    expect(target.querySelector('h1')?.textContent).toBe('Synthetic Nova');
    expect(target.querySelector('h2')?.textContent).not.toBe('Le cœur ne répond pas.');
    expect(toasts.list.map((x) => x.text)).toContain('Le cœur ne répond pas.');
  });

  it('still shows the error page when the first load fails', async () => {
    mocks.getProject.mockRejectedValueOnce(new Error('projet introuvable'));
    open('meetings');
    await settle();
    expect(target.querySelector('h2')?.textContent).toBe('projet introuvable');
    expect(target.querySelector('h1')).toBeNull();
  });
});
