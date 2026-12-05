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
}));
vi.mock('../api', () => ({
  isTauri: false,
  // Every other call answers nothing: moving between the steps only needs these.
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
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

const button = (name: string) => [...target.querySelectorAll<HTMLButtonElement>('main button')].find((b) => b.textContent?.trim() === name);
const heading = () => target.querySelector<HTMLElement>('main h1');

/** Clicks a button the way a keyboard user does: it has the focus first. */
async function press(b: HTMLButtonElement | undefined) {
  expect(b).toBeDefined();
  b!.focus();
  b!.click();
  await settle();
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
  mocks.saveSettings.mockImplementation(async (s: Settings) => s);
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
});

describe('first-launch assistant: focus when the step changes', () => {
  it('“Suivant” moves the focus to the new step’s heading', async () => {
    component = mount(Onboarding, { target });
    await settle();

    await press(button('Suivant'));

    expect(heading()?.textContent?.trim()).toBe('Agent IA');
    expect(document.activeElement).toBe(heading());
    expect(heading()?.getAttribute('tabindex')).toBe('-1');
  });

  it('“Précédent” on the second step puts the focus on the first step’s heading, not on the page', async () => {
    component = mount(Onboarding, { target });
    await settle();
    const first = heading()?.textContent?.trim();

    await press(button('Suivant'));
    await press(button('Précédent'));

    // The button pressed is gone on the first step: the focus must not fall back to <body>.
    expect(button('Précédent')).toBeUndefined();
    expect(heading()?.textContent?.trim()).toBe(first);
    expect(document.activeElement).not.toBe(document.body);
    expect(document.activeElement).toBe(heading());
  });

  it('a step chosen in the side list also moves the focus to its heading', async () => {
    component = mount(Onboarding, { target });
    await settle();
    const first = heading()?.textContent?.trim();

    await press(button('Suivant'));
    await press(button('Suivant'));
    expect(heading()?.textContent?.trim()).toBe('Dépôts lisibles');

    const railFirst = target.querySelector<HTMLButtonElement>('.steps li:first-child button');
    await press(railFirst ?? undefined);

    expect(heading()?.textContent?.trim()).toBe(first);
    expect(document.activeElement).toBe(heading());
  });

  it('leaves the focus alone when saving the step fails', async () => {
    component = mount(Onboarding, { target });
    await settle();
    mocks.saveSettings.mockRejectedValueOnce(new Error('disk full'));

    const next = button('Suivant');
    await press(next);

    expect(heading()?.textContent?.trim()).not.toBe('Agent IA');
    expect(document.activeElement).toBe(next);
  });
});
