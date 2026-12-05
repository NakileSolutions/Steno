import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Repo } from '../types';

const mocks = vi.hoisted(() => ({
  api: { listRepos: vi.fn(), pickFolder: vi.fn(), addRepo: vi.fn(), updateRepo: vi.fn(), removeRepo: vi.fn() },
  toast: vi.fn(),
  toastError: vi.fn(),
}));

vi.mock('../api', () => ({ api: mocks.api }));
vi.mock('../ui.svelte', () => ({ toast: mocks.toast, toastError: mocks.toastError, confirmDialog: vi.fn() }));

import ReposSection from '../../routes/settings/ReposSection.svelte';

const repo = (id: number, label: string): Repo => ({
  id,
  label,
  path: `/dev/${label}`,
  use_live: true,
  use_correlation: true,
  exclude_globs: '',
});

let target: HTMLElement;
let comp: ReturnType<typeof mount> | null = null;

async function settle() {
  for (let i = 0; i < 5; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
}

async function renderWith(initial: Repo[]) {
  mocks.api.listRepos.mockResolvedValue(initial);
  target = document.createElement('div');
  document.body.appendChild(target);
  comp = mount(ReposSection, { target });
  await settle();
}

function addButton(): HTMLButtonElement {
  const button = [...target.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent?.includes('Ajouter un dossier'));
  if (!button) throw new Error('add button not found');
  return button;
}

function labels(): string[] {
  return [...target.querySelectorAll<HTMLInputElement>('.label-in')].map((i) => i.value);
}

afterEach(() => {
  if (comp) unmount(comp);
  comp = null;
  target?.remove();
});

beforeEach(() => {
  vi.clearAllMocks();
});

describe('ReposSection: adding a folder that is already listed', () => {
  it('keeps the list unique, keeps the label and says it is already in the list', async () => {
    await renderWith([repo(1, 'Mon front')]);
    mocks.api.pickFolder.mockResolvedValue('/dev/web');
    // The core answers with the existing repository, under its kept label.
    mocks.api.addRepo.mockResolvedValue(repo(1, 'Mon front'));

    addButton().click();
    await settle();

    expect(labels()).toEqual(['Mon front']);
    expect(mocks.toast).toHaveBeenCalledWith('Dépôt « Mon front » déjà dans la liste.');
  });

  it('adds a new folder and says it was added', async () => {
    await renderWith([repo(1, 'Mon front')]);
    mocks.api.pickFolder.mockResolvedValue('/dev/back');
    mocks.api.addRepo.mockResolvedValue(repo(2, 'back'));

    addButton().click();
    await settle();

    expect(labels()).toEqual(['Mon front', 'back']);
    expect(mocks.toast).toHaveBeenCalledWith('Dépôt « back » ajouté.');
  });
});
