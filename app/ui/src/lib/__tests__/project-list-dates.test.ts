import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ProjectSummary } from '../types';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import { setLang } from '../i18n.svelte';
import Projects from '../../routes/Projects.svelte';

vi.mock('../api', () => ({
  isTauri: false,
  fileBase64: async () => '',
  api: new Proxy({}, { get: (_, k: string) => async () => (k === 'suggestProjects' ? [] : null) }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const day = 86_400_000;
const project = {
  id: 1, name: 'Atlas', archived: false, meeting_count: 4, open_actions: 2,
  last_meeting_at: new Date(Date.now() - day).toISOString(),
  next_meeting_at: new Date(Date.now() + day).toISOString(),
} as ProjectSummary;

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 4; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

/** What a screen reader reads for the project's link: its text, visually hidden parts included. */
const linkText = () => (target.querySelector('.plist a.pitem')?.textContent ?? '').replace(/\s+/g, ' ').trim();

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  router.route = { path: '/projects', parts: ['projects'], query: {} };
  projects.loaded = true;
  projects.list = [project];
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
  projects.list = [];
  setLang('fr');
});

describe('Project list dates (issue #306)', () => {
  it('says in words which date is the last meeting and which is the next one', async () => {
    component = mount(Projects, { target });
    await settle();
    expect(linkText()).toMatch(/Dernière réunion : hier/i);
    expect(linkText()).toMatch(/Prochaine réunion : demain/i);
  });

  it('says it in English too', async () => {
    setLang('en');
    component = mount(Projects, { target });
    await settle();
    expect(linkText()).toMatch(/Last meeting: yesterday/i);
    expect(linkText()).toMatch(/Next meeting: tomorrow/i);
  });
});
