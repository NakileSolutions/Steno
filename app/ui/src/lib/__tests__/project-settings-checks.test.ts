import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Connector, ProjectDetail, ProjectSettings, Repo } from '../types';
import { parseHash, router } from '../router.svelte';
import { dialogs, toasts } from '../ui.svelte';
import ProjectPage from '../../routes/ProjectDetail.svelte';

// The Settings tab's checkboxes and radios only follow the saved project: after a cancelled
// confirmation or a failed save, they must show the saved state again, not the clicked one.

const mocks = vi.hoisted(() => ({
  project: null as unknown as ProjectDetail,
  setProjectSettings: vi.fn(),
}));
vi.mock('../api', () => ({
  api: {
    getProject: async () => mocks.project,
    listMeetings: async () => [],
    listProjectReports: async () => [],
    listActions: async () => [],
    listDecisions: async () => [],
    listExtracts: async () => [],
    listReportTemplates: async () => [],
    getSettings: async () => ({}),
    listRepos: async (): Promise<Partial<Repo>[]> => [
      { id: 1, path: '/synthetic/atlas', label: 'Atlas', use_live: true, use_correlation: false },
      { id: 2, path: '/synthetic/borealis', label: 'Borealis', use_live: true, use_correlation: false },
    ],
    listConnectors: async (): Promise<Partial<Connector>[]> => [],
    listProjects: async () => [],
    recentRequests: async () => [],
    // Not empty: an empty list makes the Settings tab ask again and again.
    detectAgents: async () => [{ id: 'synthetic', name: 'Synthetic agent', installed: true, efforts: [] }],
    setProjectSettings: (...a: unknown[]) => mocks.setProjectSettings(...a),
  },
  onEvent: () => () => {},
  onResync: () => () => {},
  openExternal: () => {},
}));

const project = (extra: Partial<ProjectDetail> = {}): ProjectDetail => ({
  id: 7, name: 'Synthetic Nova', context: '', template: null, archived: false,
  created_at: '2026-11-01T09:00:00Z', updated_at: null, repo_ids: null, connectors: null,
  correlation: null, confidential: false, retention_days: null, agent: null,
  files: [], doc_chars: 0, doc_limit: 1000, series: [], ...extra,
});

let component: ReturnType<typeof mount> | undefined;
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

async function open(p: ProjectDetail) {
  mocks.project = p;
  router.route = parseHash('#/projects/7?tab=settings');
  target = document.createElement('div');
  document.body.appendChild(target);
  component = mount(ProjectPage, { target, props: { id: 7 } });
  await settle();
}

const check = (label: string) =>
  [...target.querySelectorAll<HTMLLabelElement>('label.check')].find((l) => l.textContent?.trim() === label)?.querySelector('input') as HTMLInputElement;
const radios = (name: string) => [...target.querySelectorAll<HTMLInputElement>(`input[type=radio][name="${name}"]`)];

function click(input: HTMLInputElement) {
  input.click();
  flushSync();
}

beforeEach(() => {
  mocks.setProjectSettings.mockReset();
  mocks.setProjectSettings.mockImplementation(async (_id: number, s: ProjectSettings) =>
    project({ repo_ids: s.repoIds, connectors: s.connectors, confidential: s.confidential }));
});
afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target?.remove();
  dialogs.current = null;
  toasts.list = [];
});

describe('project settings checkboxes', () => {
  it('unticks "confidential" again when the confirmation is cancelled', async () => {
    await open(project());
    const box = check('Projet confidentiel');
    click(box);
    expect(dialogs.current?.title).toBe('Rendre le projet confidentiel ?');
    dialogs.current!.resolve(false);
    dialogs.current = null;
    await settle();
    expect(mocks.setProjectSettings).not.toHaveBeenCalled();
    expect(box.checked).toBe(false);
  });

  it('keeps "confidential" ticked once confirmed and saved', async () => {
    await open(project());
    const box = check('Projet confidentiel');
    click(box);
    dialogs.current!.resolve(true);
    dialogs.current = null;
    await settle();
    expect(mocks.setProjectSettings).toHaveBeenCalledTimes(1);
    expect(box.checked).toBe(true);
  });

  it('ticks "confidential" again when unticking it fails', async () => {
    await open(project({ confidential: true }));
    mocks.setProjectSettings.mockRejectedValue(new Error('synthetic failure'));
    const box = check('Projet confidentiel');
    click(box);
    await settle();
    expect(mocks.setProjectSettings).toHaveBeenCalledTimes(1);
    expect(box.checked).toBe(true);
  });

  it('unticks "confidential" again when saving it fails', async () => {
    await open(project());
    mocks.setProjectSettings.mockRejectedValue(new Error('synthetic failure'));
    const box = check('Projet confidentiel');
    click(box);
    dialogs.current!.resolve(true);
    dialogs.current = null;
    await settle();
    expect(box.checked).toBe(false);
  });

  it('puts a repository checkbox back when saving it fails', async () => {
    await open(project({ repo_ids: [1] }));
    mocks.setProjectSettings.mockRejectedValue(new Error('synthetic failure'));
    const atlas = check('Atlas');
    const borealis = check('Borealis');
    click(borealis);
    click(atlas);
    await settle();
    expect(mocks.setProjectSettings).toHaveBeenCalledTimes(2);
    expect(atlas.checked).toBe(true);
    expect(borealis.checked).toBe(false);
  });

  it('checks the saved radio again when saving another choice fails', async () => {
    await open(project());
    mocks.setProjectSettings.mockRejectedValue(new Error('synthetic failure'));
    const [all, some] = radios('prepos-7');
    expect(all.checked).toBe(true);
    click(some);
    await settle();
    expect(mocks.setProjectSettings).toHaveBeenCalledTimes(1);
    expect(all.checked).toBe(true);
    expect(some.checked).toBe(false);
  });
});
