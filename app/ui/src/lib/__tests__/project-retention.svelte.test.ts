import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ProjectDetail, ProjectSettings } from '../types';
import { parseHash, router } from '../router.svelte';
import ProjectDetailScreen from '../../routes/ProjectDetail.svelte';

// A stored project retention that is none of the select's choices is shown, not blanked (#466).

const mocks = vi.hoisted(() => ({
  getProject: vi.fn(),
  getSettings: vi.fn(),
  setProjectSettings: vi.fn(),
  // The Settings tab detects the agents until one is installed: an empty list would ask again
  // and again.
  detectAgents: async () => [{ id: 'fake', installed: true, efforts: [] }],
}));
vi.mock('../api', () => ({
  isTauri: false,
  // Every other call answers nothing (lists are empty).
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => (/^(list|detect)/.test(k) ? [] : null)) }),
  onEvent: () => () => {},
  onResync: () => () => {},
  openExternal: () => {},
}));

const project = (retention_days: number | null): ProjectDetail =>
  ({
    id: 1, name: 'Atelier Pivoine', context: '', template: null, archived: false,
    created_at: '2026-01-05T09:00:00Z', updated_at: null, retention_days,
    files: [], meeting_count: 0, open_actions: 0, last_meeting_at: null, series: [],
  }) as unknown as ProjectDetail;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

describe('ProjectDetail: transcript retention', () => {
  let target: HTMLElement;
  let app: ReturnType<typeof mount> | null = null;
  const select = () => target.querySelector<HTMLSelectElement>('#pret-1')!;
  const shown = () => select().selectedOptions[0]?.textContent?.trim();

  async function open(retention: number | null, globalRetention: number | null) {
    mocks.getProject.mockResolvedValue(project(retention));
    mocks.getSettings.mockResolvedValue({ privacy: { transcript_retention_days: globalRetention }, report: {}, agent: {} });
    app = mount(ProjectDetailScreen, { target, props: { id: 1 } });
    await settle();
  }

  beforeEach(() => {
    router.route = parseHash('#/projects/1?tab=settings');
    mocks.setProjectSettings.mockImplementation(async (_id: number, s: ProjectSettings) => project(s.retentionDays));
    target = document.createElement('div');
    document.body.appendChild(target);
  });
  afterEach(() => {
    if (app) unmount(app);
    app = null;
    target.remove();
    vi.clearAllMocks();
  });

  it('shows a stored retention that is not one of the choices, without changing it', async () => {
    // 45 days, as an imported project template may set it.
    await open(45, null);
    expect(select().selectedIndex).not.toBe(-1);
    expect(shown()).toBe('45 jours');
    expect(mocks.setProjectSettings).not.toHaveBeenCalled();
  });

  it('still saves another choice picked afterwards', async () => {
    await open(45, null);
    select().value = '30';
    select().dispatchEvent(new Event('change', { bubbles: true }));
    await settle();
    expect(mocks.setProjectSettings).toHaveBeenCalledTimes(1);
    expect(mocks.setProjectSettings.mock.calls[0][1].retentionDays).toBe(30);
    expect(shown()).toBe('30 jours');
  });

  it('says the shorter limit of the settings applies when they were lowered since', async () => {
    await open(90, 30);
    expect(shown()).toBe('90 jours (limite des réglages : 30 jours)');
    expect(mocks.setProjectSettings).not.toHaveBeenCalled();
  });

  it('adds no extra option when the retention is one of the choices', async () => {
    await open(30, null);
    expect(select().options).toHaveLength(6);
    expect(shown()).toBe('30 jours');
  });
});
