import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AgentInfo, Settings } from '../types';
import { createMockBackend } from '../mock';
import { router } from '../router.svelte';
import Onboarding from '../../routes/Onboarding.svelte';

const mocks = vi.hoisted(() => ({
  getSettings: vi.fn(),
  detectAgents: vi.fn(),
  listRepos: vi.fn(),
  saveSettings: vi.fn(),
  testAgent: vi.fn(),
  checkWakeWord: vi.fn(),
  refreshConnectors: vi.fn(),
}));
vi.mock('../api', () => ({
  isTauri: false,
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const settings = await createMockBackend().invoke<Settings>('get_settings');

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const button = (name: string) => [...target.querySelectorAll<HTMLButtonElement>('main button')].find((b) => b.textContent?.trim() === name);
const heading = () => target.querySelector<HTMLElement>('main h1')?.textContent?.trim();

async function goToStep(title: string) {
  for (let i = 0; i < 8 && heading() !== title; i++) {
    button('Suivant')!.click();
    await settle();
  }
  expect(heading()).toBe(title);
}

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  location.hash = '#/onboarding';
  router.route = { path: '/onboarding', parts: ['onboarding'], query: {} };
  for (const m of Object.values(mocks)) m.mockReset();
  mocks.getSettings.mockImplementation(async () => structuredClone(settings));
  mocks.detectAgents.mockResolvedValue([] as AgentInfo[]);
  mocks.listRepos.mockResolvedValue([]);
  mocks.refreshConnectors.mockResolvedValue([]);
  mocks.saveSettings.mockImplementation(async (s: Settings) => s);
  mocks.checkWakeWord.mockResolvedValue({ errors: [], warnings: [] });
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
});

describe('first-launch assistant: results are announced (issue #299)', () => {
  it('the agent test result arrives in a status region that was already there', async () => {
    let answer: (r: { ok: boolean; message: string; duration_ms: number }) => void = () => {};
    mocks.testAgent.mockImplementation(() => new Promise((r) => (answer = r)));
    component = mount(Onboarding, { target });
    await settle();
    await goToStep('Agent IA');

    const status = target.querySelector('main [role="status"]');
    expect(status).not.toBeNull();
    button('Tester l’agent')!.click();
    await settle();
    answer({ ok: false, message: 'Agent introuvable dans le PATH', duration_ms: 0 });
    await settle();

    // Same element: a live region added together with its text is often not read.
    expect(target.querySelector('main [role="status"]')).toBe(status);
    expect(status?.textContent).toContain('Agent introuvable dans le PATH');
  });

  it('the wake-word checks are a live region that describes the “Tester…” button', async () => {
    component = mount(Onboarding, { target });
    await settle();
    await goToStep('Mot d’appel');

    const live = target.querySelector<HTMLElement>('main [aria-live="polite"]');
    expect(live).not.toBeNull();
    mocks.checkWakeWord.mockResolvedValue({ errors: ['Mot trop court.'], warnings: [] });
    const input = target.querySelector<HTMLInputElement>('input.wake')!;
    input.value = 'a';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    await new Promise((r) => setTimeout(r, 400));
    await settle();

    expect(target.querySelector('main [aria-live="polite"]')).toBe(live);
    expect(live?.textContent).toContain('Mot trop court.');
    const testButton = button('Tester…')!;
    expect(testButton.disabled).toBe(true);
    expect(testButton.getAttribute('aria-describedby')).toBe(live?.id);
  });
});
