import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AgentInfo, Repo, Settings } from '../types';
import { createMockBackend } from '../mock';
import { router } from '../router.svelte';
import { toasts } from '../ui.svelte';
import Onboarding from '../../routes/Onboarding.svelte';

const mocks = vi.hoisted(() => ({
  getSettings: vi.fn(),
  detectAgents: vi.fn(),
  listRepos: vi.fn(),
  saveSettings: vi.fn(),
  completeOnboarding: vi.fn(),
}));
vi.mock('../api', () => ({
  isTauri: false,
  // Every other call answers nothing: the first steps only need these.
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onEvent: () => () => {},
}));

// Made-up settings from the fake backend (read once: it answers after a short delay).
const settings = await createMockBackend().invoke<Settings>('get_settings');
const repo: Repo = { id: 1, label: 'atelier-demo', path: '/home/demo/code/atelier-demo', use_live: true, use_correlation: true, exclude_globs: '' };

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

/** Lets the pending promises (API answers) settle, then updates the DOM. */
async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const button = (name: string) => [...target.querySelectorAll('button')].find((b) => b.textContent?.trim() === name);
const heading = () => target.querySelector('main h1')?.textContent?.trim();

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  location.hash = '#/onboarding';
  router.route = { path: '/onboarding', parts: ['onboarding'], query: {} };
  for (const m of Object.values(mocks)) m.mockReset();
  mocks.getSettings.mockImplementation(async () => structuredClone(settings));
  mocks.detectAgents.mockResolvedValue([] as AgentInfo[]);
  mocks.listRepos.mockResolvedValue([repo]);
  mocks.saveSettings.mockImplementation(async (s: Settings) => s);
  mocks.completeOnboarding.mockResolvedValue(null);
  toasts.list = [];
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
});

describe('first-launch assistant when reading the settings fails', () => {
  it('shows the error with a retry button, and the steps once the retry succeeds', async () => {
    mocks.getSettings.mockRejectedValueOnce(new Error('database is locked'));
    component = mount(Onboarding, { target });
    await settle();

    expect(target.querySelector('main')?.textContent).toContain('database is locked');
    expect(target.querySelector('[role="alert"] h2')?.textContent?.trim()).toBe('Impossible de lire les réglages');
    const retry = button('Réessayer');
    expect(retry).toBeDefined();

    retry!.click();
    await settle();

    expect(mocks.getSettings).toHaveBeenCalledTimes(2);
    expect(target.querySelector('[role="alert"]')).toBeNull();
    expect(heading()).toBeDefined();
    expect(button('Suivant')).toBeDefined();
  });

  it('can skip the assistant without saving anything', async () => {
    mocks.getSettings.mockRejectedValue(new Error('database is locked'));
    component = mount(Onboarding, { target });
    await settle();

    button('Passer l’assistant')!.click();
    await settle();

    expect(mocks.completeOnboarding).toHaveBeenCalledTimes(1);
    expect(location.hash).toBe('#/meetings');
  });
});

describe('first-launch assistant when detecting the agents fails', () => {
  it('still lists the repositories', async () => {
    mocks.detectAgents.mockRejectedValue(new Error('agent CLI crashed'));
    component = mount(Onboarding, { target });
    await settle();

    // Permissions, agent, then repositories.
    button('Suivant')!.click();
    await settle();
    button('Suivant')!.click();
    await settle();

    expect(heading()).toBe('Dépôts lisibles');
    expect(target.querySelector('.repos')?.textContent).toContain('atelier-demo');
  });
});

describe('first-launch assistant with an agent CLI that does not start', () => {
  it('shows its error instead of a version, and does not let the user pick it', async () => {
    const agents = await createMockBackend().invoke<AgentInfo[]>('detect_agents');
    const error = '« claude --version » a échoué : Error: Cannot find module x';
    mocks.detectAgents.mockResolvedValue(agents.map((a) => (a.id === 'claude-code' ? { ...a, version: null, error } : a)));
    component = mount(Onboarding, { target });
    await settle();

    button('Suivant')!.click();
    await settle();

    expect(heading()).toBe('Agent IA');
    const row = (value: string) => target.querySelector<HTMLInputElement>(`input[name="ob-agent"][value="${value}"]`)!.closest('label')!;
    expect(row('claude-code').textContent).toContain(error);
    expect(row('claude-code').querySelector('input')!.disabled).toBe(true);
    expect(row('codex').querySelector('input')!.disabled).toBe(false);
  });
});
