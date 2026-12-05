import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ProjectSummary } from '../types';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import Projects from '../../routes/Projects.svelte';

vi.mock('../api', () => ({
  isTauri: false,
  fileBase64: async () => '',
  // The list screen only needs project suggestions here: none.
  api: new Proxy({}, { get: (_, k: string) => async () => (k === 'suggestProjects' ? [] : null) }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const project = (id: number, name: string, archived: boolean): ProjectSummary =>
  ({ id, name, archived, meeting_count: 2, open_actions: 0, last_meeting_at: null, next_meeting_at: null }) as ProjectSummary;

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 4; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const button = (text: string) => [...target.querySelectorAll('button')].find((b) => b.textContent?.trim() === text);
const rows = () => [...target.querySelectorAll('.plist a.pitem')].map((a) => a.querySelector('.title')?.textContent);

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  router.route = { path: '/projects', parts: ['projects'], query: {} };
  projects.loaded = true;
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
  projects.list = [];
});

describe('Projects list empty states', () => {
  it('says every project is archived and offers to show them, instead of the first-project pitch', async () => {
    projects.list = [project(1, 'Nova', true), project(2, 'Orion', true)];
    component = mount(Projects, { target });
    await settle();

    expect(target.textContent).not.toContain('Aucun projet pour l’instant.');
    expect(button('Créer un projet')).toBeUndefined();
    expect(target.textContent).toContain('Tous vos projets sont archivés.');
    expect(rows()).toEqual([]);

    button('Afficher les 2 projets archivés')!.click();
    await settle();
    expect(rows()).toEqual(['Nova', 'Orion']);
    expect(target.textContent).not.toContain('Tous vos projets sont archivés.');
    expect(target.querySelector<HTMLInputElement>('label.check input[type="checkbox"]')?.checked).toBe(true);
  });

  it('words the message for a single archived project', async () => {
    projects.list = [project(1, 'Nova', true)];
    component = mount(Projects, { target });
    await settle();

    expect(target.textContent).toContain('Votre projet est archivé.');
    button('Afficher le projet archivé')!.click();
    await settle();
    expect(rows()).toEqual(['Nova']);
  });

  it('keeps the first-project pitch when there is no project at all', async () => {
    projects.list = [];
    component = mount(Projects, { target });
    await settle();

    expect(target.textContent).toContain('Aucun projet pour l’instant.');
    expect(button('Créer un projet')).toBeDefined();
    expect(target.textContent).not.toContain('Tous vos projets sont archivés.');
  });
});
