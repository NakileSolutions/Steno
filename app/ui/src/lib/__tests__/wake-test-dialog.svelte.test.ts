import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { defaultSettings } from '../mock-data';
import { setLang } from '../i18n.svelte';
import WakeTest from '../../routes/settings/WakeTest.svelte';

// The wake-word test dialog is driven by speech (issue #303): after each try, screen readers hear
// whether it was detected, and the focus never falls out of the dialog when the main button is
// disabled while listening or replaced by the next step's.

const mocks = vi.hoisted(() => ({
  wakeTestRecord: vi.fn(),
  wakeDetect: vi.fn(),
}));
vi.mock('../api', () => ({
  isTauri: false,
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;
/** Texts heard, one per try: a missed try says "nothing". */
let heard: string[];

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  HTMLDialogElement.prototype.showModal = function (this: HTMLDialogElement) {
    this.open = true;
  };
  heard = ['Sténo cherche le budget', 'nothing', 'Sténo cherche le planning', 'Sténo cherche la note', 'Sténo cherche le devis', 'Une phrase sans rapport.'];
  mocks.wakeTestRecord.mockImplementation(async () => {
    // A browser drops the focus of a button once it is disabled (while listening).
    (document.activeElement as HTMLElement | null)?.blur();
    return { text: heard.shift() ?? '' };
  });
  mocks.wakeDetect.mockImplementation(async (text: string) => ({ detected: text.startsWith('Sténo'), intent: text.startsWith('Sténo') ? 'search' : null }));
});
afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
  setLang('fr');
});

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const status = () => target.querySelector('[role="status"]')?.textContent?.trim();
const focused = () => document.activeElement as HTMLElement | null;
const primary = () => target.querySelector<HTMLElement>('button.primary');
const current = () => target.querySelector('[aria-current="step"]')?.textContent?.trim();

async function activate(el: HTMLElement | null) {
  expect(el).not.toBeNull();
  el!.focus();
  el!.click();
  await settle();
}

describe('wake-word test dialog', () => {
  it('announces each try and the result, and keeps the focus on the step’s main control', async () => {
    const settings = $state(defaultSettings());
    component = mount(WakeTest, { target, props: { settings, onclose: () => {} } });
    await settle();
    expect(current()).toBe('1. Cinq essais');

    await activate(primary());
    expect(status()).toBe('Essai 1 : détecté. Détection : 1/1');
    expect(focused()?.textContent).toContain('Enregistrer l’essai 2/5');

    await activate(primary());
    expect(status()).toBe('Essai 2 : raté. Détection : 1/2');
    expect(focused()?.textContent).toContain('Enregistrer l’essai 3/5');

    for (let i = 3; i <= 5; i++) await activate(focused());
    expect(status()).toBe('Essai 5 : détecté. Détection : 4/5');
    // The 5th try replaced "Enregistrer l'essai" with "Continuer".
    expect(focused()?.textContent?.trim()).toBe('Continuer');

    await activate(focused());
    expect(current()).toBe('2. Texte piège');
    expect(focused()?.textContent?.trim()).toBe('Commencer la lecture');

    await activate(focused());
    expect(current()).toBe('3. Résultat');
    expect(status()).toBe('Résultat : 4/5 commandes détectées. 0 faux déclenchement.');
    expect(focused()?.getAttribute('aria-label')).toBe('Résultat');
  });

  it('speaks English in the English interface', async () => {
    setLang('en');
    const settings = $state(defaultSettings());
    component = mount(WakeTest, { target, props: { settings, onclose: () => {} } });
    await settle();
    await activate(primary());
    expect(status()).toBe('Try 1: detected. Detected: 1/1');
    await activate(primary());
    expect(status()).toBe('Try 2: missed. Detected: 1/2');
  });
});
