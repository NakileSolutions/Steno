import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ProjectSummary } from '../types';
import { projects } from '../projects.svelte';
import Tray from '../../routes/Tray.svelte';

// The menu bar panel is mounted once for the app's lifetime: its project picker follows the
// projects created, renamed, archived or deleted afterwards (`steno://meetings`, issue #421).

const mocks = vi.hoisted(() => ({
  listProjects: vi.fn(),
  startMeeting: vi.fn(),
  handlers: new Map<string, Set<(p: unknown) => void>>(),
}));
vi.mock('../api', () => ({
  isTauri: true,
  openMain: () => {},
  openExternal: () => {},
  // Every other call answers an empty list (or nothing for the settings and suggestions).
  api: new Proxy(
    {},
    {
      get: (_, k: string) =>
        k in mocks
          ? mocks[k as keyof typeof mocks]
          : async () => (k === 'getSettings' ? {} : k === 'liveState' || k === 'suggestProject' ? null : []),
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

const project = (id: number, name: string, archived = false): ProjectSummary => ({
  id, name, archived, context: '', template: null, created_at: '2026-11-01T09:00:00Z', updated_at: null,
  meeting_count: 0, open_actions: 0, last_meeting_at: null, next_meeting_at: null,
}) as unknown as ProjectSummary;

let list: ProjectSummary[];
let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

/** The core says the list changed (here: a project was created, renamed, archived or deleted). */
function meetingsChanged() {
  for (const f of mocks.handlers.get('steno://meetings') ?? []) f(null);
}

const select = () => target.querySelector<HTMLSelectElement>('select[aria-label="Projet de la réunion"]');
const options = () => [...(select()?.options ?? [])].map((o) => o.textContent);

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  mocks.handlers.clear();
  mocks.listProjects.mockReset();
  mocks.startMeeting.mockReset();
  projects.list = [];
  projects.loaded = false;
  list = [project(1, 'Lighthouse survey')];
  mocks.listProjects.mockImplementation(async () => list);
  mocks.startMeeting.mockResolvedValue(null);
});

afterEach(() => {
  if (component) unmount(component);
  component = null;
  target.remove();
});

describe('menu bar panel project picker', () => {
  it('lists projects created and renamed after the panel was mounted', async () => {
    component = mount(Tray, { target });
    await settle();
    expect(options()).toEqual(['Sans projet', 'Lighthouse survey']);

    list = [project(1, 'Lighthouse survey phase 2'), project(2, 'Harbor Bridge retrofit')];
    meetingsChanged();
    await settle();
    expect(options()).toEqual(['Sans projet', 'Harbor Bridge retrofit', 'Lighthouse survey phase 2']);
  });

  it('drops a selected project once it is archived or deleted', async () => {
    list = [project(1, 'Lighthouse survey'), project(2, 'Harbor Bridge retrofit')];
    component = mount(Tray, { target });
    await settle();
    const sel = select()!;
    sel.value = '2';
    sel.dispatchEvent(new Event('change', { bubbles: true }));
    flushSync();

    list = [project(1, 'Lighthouse survey'), project(2, 'Harbor Bridge retrofit', true)];
    meetingsChanged();
    await settle();
    expect(options()).toEqual(['Sans projet', 'Lighthouse survey']);
    expect(select()!.value).toBe('');

    [...target.querySelectorAll('button')].find((b) => b.textContent?.includes('Démarrer l’écoute'))!.click();
    await settle();
    expect(mocks.startMeeting).toHaveBeenCalledWith(undefined, false, null);
  });

  it('stops following the list once unmounted', async () => {
    component = mount(Tray, { target });
    await settle();
    unmount(component);
    component = null;
    expect(mocks.handlers.get('steno://meetings')?.size ?? 0).toBe(0);
  });
});
