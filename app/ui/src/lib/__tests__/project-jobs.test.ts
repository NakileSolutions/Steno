import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Action, ProjectDetail, ProjectJob, ProjectReport } from '../types';
import { router } from '../router.svelte';
import { toasts } from '../ui.svelte';
import ProjectPage from '../../routes/ProjectDetail.svelte';

// The project page follows its status update and action check from the core (`status_job`,
// `check_job`, `steno://meetings` when they end), never from a timer (issue #468).

const mocks = vi.hoisted(() => ({
  getProject: vi.fn(),
  refreshProjectStatus: vi.fn(),
  checkProjectActions: vi.fn(),
  listActions: vi.fn(),
  listProjectReports: vi.fn(),
  handlers: new Map<string, Set<(p: unknown) => void>>(),
}));
vi.mock('../api', () => ({
  isTauri: true,
  openExternal: () => {},
  // Every other call answers an empty list (or nothing for the settings).
  api: new Proxy(
    {},
    {
      get: (_, k: string) =>
        k in mocks ? mocks[k as keyof typeof mocks] : async () => (k === 'getSettings' ? {} : k === 'projectBrief' || k === 'liveState' ? null : []),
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

const running: ProjectJob = { state: 'running', error: null, finished_at: null };
const failed = (error: string): ProjectJob => ({ state: 'error', error, finished_at: '2026-11-25T09:00:00Z' });

let project: ProjectDetail;
const report: ProjectReport = {
  meeting_id: 'synthetic-a', title: 'Revue Nova', started_at: '2026-11-24T10:00:00+01:00', version: 1,
  generated_at: '2026-11-24T11:00:00+01:00', markdown: '# Revue Nova\n',
};
const action = { id: 1, meeting_id: 'synthetic-a', owner: 'Léa', text: 'Publier l’export', due: null, status: 'open' } as unknown as Action;

let components: ReturnType<typeof mount>[] = [];
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

function open(tab: string) {
  router.route = { path: '/projects/7', parts: ['projects', '7'], query: { tab } };
  components.push(mount(ProjectPage, { target, props: { id: 7 } }));
  flushSync();
}

/** The core says the list changed (here: a project job ended); the page reloads after a short delay. */
async function meetingsChanged() {
  for (const f of mocks.handlers.get('steno://meetings') ?? []) f(null);
  await new Promise((r) => setTimeout(r, 400));
}

const button = (text: string) => [...target.querySelectorAll('button')].find((b) => b.textContent?.trim() === text);

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  mocks.handlers.clear();
  for (const m of [mocks.getProject, mocks.refreshProjectStatus, mocks.checkProjectActions, mocks.listActions, mocks.listProjectReports]) m.mockReset();
  project = {
    id: 7, name: 'Synthetic Nova', context: '', template: null, archived: false, created_at: '2026-11-01T09:00:00Z', updated_at: null,
    files: [], doc_chars: 0, doc_limit: 100_000,
    status: { markdown: '## Où en est le projet\n- Export en recette\n', updated_at: '2026-11-24T12:00:00Z', context_proposal: null, stale: false },
    status_job: null, check_job: null,
  } as ProjectDetail;
  mocks.getProject.mockImplementation(async () => structuredClone(project));
  mocks.listProjectReports.mockResolvedValue([report]);
  mocks.listActions.mockResolvedValue([action]);
  toasts.list = [];
});

afterEach(async () => {
  for (const c of components) await unmount(c);
  components = [];
  target.remove();
});

describe('project jobs', () => {
  it('gives « Mettre à jour » back as soon as the update fails, and says why on the page', async () => {
    mocks.refreshProjectStatus.mockImplementation(async () => {
      project.status_job = running;
      return null;
    });
    open('status');
    await settle();
    button('Mettre à jour')!.click();
    await settle();
    expect(mocks.refreshProjectStatus).toHaveBeenCalledWith(7);
    expect(button('Mise à jour…')?.disabled).toBe(true);

    // The agent fails at once: the core records it and says the list changed.
    project.status_job = failed('Codex : non connecté.');
    await meetingsChanged();
    await settle();
    expect(button('Mettre à jour')?.disabled).toBe(false);
    expect(target.textContent).toContain('Échec de la dernière mise à jour : Codex : non connecté.');

    // Asked again and written: the failure goes.
    project.status_job = null;
    button('Mettre à jour')!.click();
    await settle();
    expect(target.textContent).not.toContain('Échec de la dernière mise à jour');
  });

  it('keeps « Vérifier avec l’agent » disabled while the core says the check runs, even after coming back', async () => {
    project.check_job = running;
    open('actions');
    await settle();
    expect(button('Vérification…')?.disabled).toBe(true);

    project.check_job = failed('Quota de l’agent épuisé.');
    await meetingsChanged();
    await settle();
    expect(button('Vérifier avec l’agent')?.disabled).toBe(false);
    expect(target.textContent).toContain('Échec de la dernière vérification : Quota de l’agent épuisé.');
  });

  it('shows why a queued update waits', async () => {
    project.status_job = { state: 'pending', error: 'Quota de Codex épuisé : nouvel essai à 14 h.', finished_at: null };
    open('status');
    await settle();
    expect(button('Mise à jour…')?.disabled).toBe(true);
    expect(target.textContent).toContain('En attente : Quota de Codex épuisé : nouvel essai à 14 h.');
  });

  it('gives the button back when the core refuses to queue the job', async () => {
    mocks.checkProjectActions.mockRejectedValue('Aucune source lisible pour ce projet.');
    open('actions');
    await settle();
    button('Vérifier avec l’agent')!.click();
    await settle();
    expect(button('Vérifier avec l’agent')?.disabled).toBe(false);
    expect(toasts.list.length).toBe(1);
  });
});
