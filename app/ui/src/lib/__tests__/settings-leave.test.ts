import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Settings } from '../types';
import { defaultSettings } from '../mock-data';
import { navigate, router } from '../router.svelte';
import { dialogs, toasts } from '../ui.svelte';
import SettingsScreen from '../../routes/Settings.svelte';
import Dialogs from '../components/Dialogs.svelte';

// Leaving the Settings screen with unsaved changes asks what to do with them (#470).

const mocks = vi.hoisted(() => ({
  getSettings: vi.fn(),
  saveSettings: vi.fn(),
  setUnsavedChanges: vi.fn(),
}));
vi.mock('../api', () => ({
  isTauri: false,
  // Every other call answers nothing (lists are empty): the screen stays mounted here once the
  // route has left Settings, and shows its first section.
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => (/^(list|detect)/.test(k) ? [] : null)) }),
  onEvent: () => () => {},
  onResync: () => () => {},
  openExternal: () => {},
}));

let components: ReturnType<typeof mount>[] = [];
let target: HTMLElement;
let screen: ReturnType<typeof mount> | null = null;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const input = (id: string) => target.querySelector<HTMLInputElement>(`#${id}`)!;
async function type(id: string, value: string) {
  input(id).value = value;
  input(id).dispatchEvent(new Event('input', { bubbles: true }));
  await settle();
}
const dialog = () => target.querySelector<HTMLDialogElement>('dialog[open]');
const dialogButton = (label: string) => [...(dialog()?.querySelectorAll('button') ?? [])].find((b) => b.textContent?.trim() === label);
async function answer(label: string) {
  dialogButton(label)!.click();
  await settle();
}

let stored: Settings;

beforeEach(async () => {
  target = document.createElement('div');
  document.body.appendChild(target);
  // jsdom has no modal dialogs.
  HTMLDialogElement.prototype.showModal = function (this: HTMLDialogElement) {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function (this: HTMLDialogElement) {
    this.open = false;
  };
  navigate('/settings?section=profile', { replace: true });
  stored = defaultSettings();
  mocks.getSettings.mockReset().mockImplementation(async () => structuredClone(stored));
  mocks.saveSettings.mockReset().mockImplementation(async (s: Settings) => {
    stored = structuredClone(s);
    return structuredClone(stored);
  });
  mocks.setUnsavedChanges.mockReset().mockResolvedValue(null);
  toasts.list = [];
  dialogs.current = null;
  components.push(mount(Dialogs, { target }));
  screen = mount(SettingsScreen, { target });
  await settle();
});

afterEach(async () => {
  if (screen) await unmount(screen);
  screen = null;
  for (const c of components) await unmount(c);
  components = [];
  target.remove();
});

describe('leaving the Settings screen with unsaved changes', () => {
  it('leaves without asking when nothing was changed', async () => {
    navigate('/meetings');
    await settle();
    expect(router.route.path).toBe('/meetings');
    expect(dialog()).toBeNull();
  });

  it('moves between Settings sections without asking', async () => {
    await type('p-role', 'Développeuse front-end');
    navigate('/settings?section=privacy');
    await settle();
    expect(router.route.query.section).toBe('privacy');
    expect(dialog()).toBeNull();
  });

  it('asks, and "Annuler" stays on the screen with the changes', async () => {
    await type('p-role', 'Développeuse front-end');
    navigate('/meetings');
    await settle();
    expect(dialog()?.textContent).toContain('Enregistrer les modifications des réglages ?');
    expect(router.route.path).toBe('/settings');

    await answer('Annuler');
    expect(dialog()).toBeNull();
    expect(router.route.path).toBe('/settings');
    expect(location.hash).toBe('#/settings?section=profile');
    expect(input('p-role').value).toBe('Développeuse front-end');
    expect(mocks.saveSettings).not.toHaveBeenCalled();
  });

  it('"Ne pas enregistrer" leaves and saves nothing', async () => {
    await type('p-role', 'Développeuse front-end');
    navigate('/meetings');
    await settle();
    await answer('Ne pas enregistrer');
    expect(router.route.path).toBe('/meetings');
    expect(location.hash).toBe('#/meetings');
    expect(mocks.saveSettings).not.toHaveBeenCalled();
  });

  it('"Enregistrer" saves the changes, then leaves', async () => {
    await type('p-role', 'Développeuse front-end');
    navigate('/meetings/abc');
    await settle();
    await answer('Enregistrer');
    expect(mocks.saveSettings).toHaveBeenCalledTimes(1);
    expect(stored.profile.role).toBe('Développeuse front-end');
    expect(router.route.path).toBe('/meetings/abc');
  });

  it('leaving right after "Enregistrer" waits for the save instead of asking', async () => {
    let answerSave = () => {};
    mocks.saveSettings.mockImplementation(
      (s: Settings) => new Promise<Settings>((resolve) => (answerSave = () => resolve(structuredClone((stored = structuredClone(s)))))),
    );
    await type('p-role', 'Développeuse front-end');
    [...target.querySelectorAll('button')].find((b) => b.textContent?.trim() === 'Enregistrer')!.click();
    await settle();
    navigate('/meetings');
    await settle();
    expect(router.route.path).toBe('/settings');
    answerSave();
    await settle();
    expect(dialog()).toBeNull();
    expect(router.route.path).toBe('/meetings');
    expect(stored.profile.role).toBe('Développeuse front-end');
  });

  it('stays on the screen when saving fails', async () => {
    mocks.saveSettings.mockRejectedValue(new Error('Disque plein'));
    await type('p-role', 'Développeuse front-end');
    navigate('/meetings');
    await settle();
    await answer('Enregistrer');
    expect(router.route.path).toBe('/settings');
    expect(toasts.list.map((t) => t.text)).toContain('Disque plein');
    expect(input('p-role').value).toBe('Développeuse front-end');
  });

  it('asks on a link or Back too (hash change), showing Settings in the address meanwhile', async () => {
    await type('p-role', 'Développeuse front-end');
    location.hash = '#/actions';
    await settle();
    expect(dialog()?.textContent).toContain('Enregistrer les modifications des réglages ?');
    expect(router.route.path).toBe('/settings');
    expect(location.hash).toBe('#/settings?section=profile');

    await answer('Ne pas enregistrer');
    expect(router.route.path).toBe('/actions');
    expect(location.hash).toBe('#/actions');
  });

  it('goes where the latest navigation asked while the question was open', async () => {
    await type('p-role', 'Développeuse front-end');
    navigate('/meetings');
    await settle();
    navigate('/projects');
    await settle();
    await answer('Ne pas enregistrer');
    expect(router.route.path).toBe('/projects');
  });

  it('asks the browser to confirm closing the page only while there are unsaved changes', async () => {
    const close = () => {
      const e = new Event('beforeunload', { cancelable: true });
      window.dispatchEvent(e);
      return e.defaultPrevented;
    };
    expect(close()).toBe(false);
    await type('p-role', 'Développeuse front-end');
    expect(close()).toBe(true);
  });

  it('no longer guards navigation once the screen is gone', async () => {
    await type('p-role', 'Développeuse front-end');
    await unmount(screen!);
    screen = null;
    navigate('/meetings');
    await settle();
    expect(router.route.path).toBe('/meetings');
    expect(dialog()).toBeNull();
  });
});

// Closing the window only hides it: the app keeps a hidden window with unsaved changes (#889).
describe('telling the app about unsaved changes', () => {
  const told = () => mocks.setUnsavedChanges.mock.calls.map(([on]) => on);

  it('says nothing while nothing was changed', () => {
    expect(told()).toEqual([]);
  });

  it('on the first edit, then off once saved', async () => {
    await type('p-role', 'Développeuse');
    await type('p-role', 'Développeuse front-end');
    expect(told()).toEqual([true]);
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 's', metaKey: true }));
    await settle();
    expect(told()).toEqual([true, false]);
  });

  it('off when the screen is left without saving', async () => {
    await type('p-role', 'Développeuse');
    navigate('/meetings');
    await settle();
    await answer('Ne pas enregistrer');
    await unmount(screen!);
    screen = null;
    expect(told()).toEqual([true, false]);
  });
});
