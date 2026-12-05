import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AgentInfo, Connector, ProjectDetail, Settings } from '../types';
import { createMockBackend } from '../mock';
import { router } from '../router.svelte';
import { toasts } from '../ui.svelte';
import Onboarding from '../../routes/Onboarding.svelte';
import ProjectPage from '../../routes/ProjectDetail.svelte';

// An empty answer is an answer: the connectors (onboarding) and the installed agents (project
// Settings tab) are asked once, not again and again while the list stays empty (issue #451).
// Each call makes the core run the agent CLIs.

const mocks = vi.hoisted(() => ({
  getSettings: vi.fn(),
  detectAgents: vi.fn(),
  refreshConnectors: vi.fn(),
  saveSettings: vi.fn(),
  getProject: vi.fn(),
}));
vi.mock('../api', () => ({
  isTauri: false,
  openExternal: () => {},
  // Every other call answers an empty list (or nothing for these few).
  api: new Proxy(
    {},
    {
      get: (_, k: string) =>
        k in mocks ? mocks[k as keyof typeof mocks] : async () => (k === 'projectBrief' || k === 'liveState' || k === 'checkWakeWord' ? null : []),
    },
  ),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

// Made-up settings from the fake backend (read once: it answers after a short delay).
const settings = await createMockBackend().invoke<Settings>('get_settings');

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

const later = <T>(value: T) => new Promise<T>((r) => setTimeout(() => r(value), 1));
const button = (name: string) => [...target.querySelectorAll('button')].find((b) => b.textContent?.trim() === name);
const heading = () => target.querySelector('main h1')?.textContent?.trim();

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  for (const m of Object.values(mocks)) m.mockReset();
  mocks.getSettings.mockImplementation(async () => structuredClone(settings));
  // Both answer after a moment, like the core running the CLIs (and so a loop does not starve the timers).
  mocks.detectAgents.mockImplementation(() => later([] as AgentInfo[]));
  mocks.refreshConnectors.mockImplementation(() => later([] as Connector[]));
  mocks.saveSettings.mockImplementation(async (s: Settings) => s);
  mocks.getProject.mockResolvedValue({
    id: 7, name: 'Synthetic Nova', context: '', template: null, archived: false, created_at: '2026-11-01T09:00:00Z', updated_at: null,
    files: [], doc_chars: 0, doc_limit: 100_000, status: null, status_job: null, check_job: null,
  } as unknown as ProjectDetail);
  toasts.list = [];
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
});

describe('onboarding « Connecteurs » step with no connector', () => {
  it('asks the agent once, and again only when « Rafraîchir » is clicked', async () => {
    location.hash = '#/onboarding';
    router.route = { path: '/onboarding', parts: ['onboarding'], query: {} };
    component = mount(Onboarding, { target });
    await settle();
    // Permissions, agent, repositories, then connectors.
    for (let i = 0; i < 3; i++) {
      button('Suivant')!.click();
      await settle();
    }
    expect(heading()).toBe('Connecteurs');
    await settle();

    expect(mocks.refreshConnectors).toHaveBeenCalledTimes(1);
    expect(target.textContent).toContain('Aucun connecteur activable.');

    button('Rafraîchir')!.click();
    await settle();
    await settle();
    expect(mocks.refreshConnectors).toHaveBeenCalledTimes(2);
  });
});

describe('project Settings tab with no installed agent', () => {
  it('detects the agents once', async () => {
    router.route = { path: '/projects/7', parts: ['projects', '7'], query: { tab: 'settings' } };
    component = mount(ProjectPage, { target, props: { id: 7 } });
    await settle();
    await settle();

    expect(mocks.detectAgents).toHaveBeenCalledTimes(1);

    // Leaving the tab and coming back does not run the CLIs again.
    router.route = { ...router.route, query: { tab: 'meetings' } };
    await settle();
    router.route = { ...router.route, query: { tab: 'settings' } };
    await settle();
    expect(mocks.detectAgents).toHaveBeenCalledTimes(1);
  });

  it('asks again when the tab is opened again after a failed detection', async () => {
    mocks.detectAgents.mockRejectedValueOnce(new Error('agent CLI crashed'));
    router.route = { path: '/projects/7', parts: ['projects', '7'], query: { tab: 'settings' } };
    component = mount(ProjectPage, { target, props: { id: 7 } });
    await settle();
    expect(mocks.detectAgents).toHaveBeenCalledTimes(1);

    router.route = { ...router.route, query: { tab: 'meetings' } };
    await settle();
    router.route = { ...router.route, query: { tab: 'settings' } };
    await settle();
    expect(mocks.detectAgents).toHaveBeenCalledTimes(2);
  });
});
