import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AgentInfo, Repo, Settings } from '../types';
import { createMockBackend } from '../mock';
import { upsertById } from '../group';
import { router } from '../router.svelte';
import { toasts } from '../ui.svelte';
import ReposSection from '../../routes/settings/ReposSection.svelte';
import Onboarding from '../../routes/Onboarding.svelte';

// Adding a folder that is already in the repositories list (issue #479): the core answers with
// the existing entry, which replaces the listed one instead of being appended (duplicate key).

const mocks = vi.hoisted(() => ({
  getSettings: vi.fn(),
  detectAgents: vi.fn(),
  listRepos: vi.fn(),
  pickFolder: vi.fn(),
  addRepo: vi.fn(),
  saveSettings: vi.fn(),
}));
vi.mock('../api', () => ({
  isTauri: false,
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const settings = await createMockBackend().invoke<Settings>('get_settings');
const front: Repo = { id: 7, label: 'Mon front', path: '/home/demo/code/web', use_live: true, use_correlation: true, exclude_globs: '' };

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const button = (name: string) => [...target.querySelectorAll('button')].find((b) => b.textContent?.trim() === name);
const toastTexts = () => toasts.list.map((x) => x.text);

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  for (const m of Object.values(mocks)) m.mockReset();
  mocks.getSettings.mockImplementation(async () => structuredClone(settings));
  mocks.detectAgents.mockResolvedValue([] as AgentInfo[]);
  mocks.listRepos.mockImplementation(async () => [structuredClone(front)]);
  mocks.pickFolder.mockResolvedValue(front.path);
  mocks.addRepo.mockImplementation(async () => structuredClone(front));
  mocks.saveSettings.mockImplementation(async (s: Settings) => s);
  toasts.list = [];
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
});

describe('upsertById', () => {
  it('replaces the item with the same id, or appends a new one', () => {
    const list = [
      { id: 1, v: 'a' },
      { id: 2, v: 'b' },
    ];
    expect(upsertById(list, { id: 2, v: 'B' })).toBe(false);
    expect(upsertById(list, { id: 3, v: 'c' })).toBe(true);
    expect(list).toEqual([
      { id: 1, v: 'a' },
      { id: 2, v: 'B' },
      { id: 3, v: 'c' },
    ]);
  });
});

describe('adding a folder already listed', () => {
  it('Settings: keeps one entry with its label and says it is already there', async () => {
    component = mount(ReposSection, { target });
    await settle();
    button('Ajouter un dossier…')!.click();
    await settle();

    const labels = [...target.querySelectorAll<HTMLInputElement>('.repo input.label-in')].map((i) => i.value);
    expect(labels).toEqual(['Mon front']);
    expect(toastTexts()).toEqual(['« Mon front » est déjà dans la liste.']);

    // A new folder is still appended.
    mocks.addRepo.mockResolvedValueOnce({ ...front, id: 8, label: 'docs', path: '/home/demo/code/docs' });
    button('Ajouter un dossier…')!.click();
    await settle();
    expect(target.querySelectorAll('.repo').length).toBe(2);
    expect(toastTexts().at(-1)).toBe('Dépôt « docs » ajouté.');
  });

  it('first-launch assistant: keeps one entry and says it is already there', async () => {
    location.hash = '#/onboarding';
    router.route = { path: '/onboarding', parts: ['onboarding'], query: {} };
    component = mount(Onboarding, { target });
    await settle();
    button('Suivant')!.click();
    await settle();
    button('Suivant')!.click();
    await settle();

    button('Ajouter un dossier…')!.click();
    await settle();
    expect(target.querySelectorAll('.repos li').length).toBe(1);
    expect(toastTexts()).toEqual(['« Mon front » est déjà dans la liste.']);
  });

  it('fake backend: answers with the listed entry, label kept unless one is given', async () => {
    const b = createMockBackend();
    const first = await b.invoke<Repo>('add_repo', { path: '/home/demo/code/atelier' });
    await b.invoke('update_repo', { repo: { ...first, label: 'Atelier' } });
    const again = await b.invoke<Repo>('add_repo', { path: '/home/demo/code/atelier' });
    expect([again.id, again.label]).toEqual([first.id, 'Atelier']);
    const renamed = await b.invoke<Repo>('add_repo', { path: '/home/demo/code/atelier', label: 'Atelier (web)' });
    expect([renamed.id, renamed.label]).toEqual([first.id, 'Atelier (web)']);
    expect((await b.invoke<Repo[]>('list_repos')).filter((r) => r.path === '/home/demo/code/atelier').length).toBe(1);
  });
});
