import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Settings } from '../types';
import { defaultSettings } from '../mock-data';
import { mergeEdits } from '../merge';
import { router } from '../router.svelte';
import { toasts } from '../ui.svelte';
import SettingsScreen from '../../routes/Settings.svelte';

// Settings changed elsewhere (`steno settings import`, another window) while the Settings
// screen is open (#471).

const mocks = vi.hoisted(() => ({
  getSettings: vi.fn(),
  saveSettings: vi.fn(),
  listeners: new Map<string, (p: unknown) => void>(),
}));
vi.mock('../api', () => ({
  isTauri: false,
  // Every other call answers nothing: the profile section only needs the settings.
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onEvent: (name: string, cb: (p: unknown) => void) => {
    mocks.listeners.set(name, cb);
    return () => mocks.listeners.delete(name);
  },
  openExternal: () => {},
}));

describe('mergeEdits', () => {
  const base = { a: 1, b: { c: 'x', d: ['k'] }, e: true };

  it('takes the outside value of a field the user did not change', () => {
    const ours = { ...base, a: 2 };
    const theirs = { ...base, b: { ...base.b, d: ['k', 'l'] } };
    expect(mergeEdits(base, ours, theirs)).toEqual({ value: { a: 2, b: { c: 'x', d: ['k', 'l'] }, e: true }, conflicts: [] });
  });

  it("keeps the user's value of a field changed on both sides, and names it", () => {
    const ours = { ...base, b: { ...base.b, c: 'mine' } };
    const theirs = { ...base, b: { ...base.b, c: 'theirs' }, e: false };
    expect(mergeEdits(base, ours, theirs)).toEqual({ value: { a: 1, b: { c: 'mine', d: ['k'] }, e: false }, conflicts: ['b.c'] });
  });

  it('is no conflict when both sides made the same change', () => {
    const ours = { ...base, a: 3 };
    expect(mergeEdits(base, ours, { ...base, a: 3 })).toEqual({ value: ours, conflicts: [] });
  });

  it("keeps the outside key order, so an unchanged draft serializes like the outside value", () => {
    const theirs = { e: false, a: 1, b: base.b };
    expect(JSON.stringify(mergeEdits(base, base, theirs).value)).toBe(JSON.stringify(theirs));
  });
});

let components: ReturnType<typeof mount>[] = [];
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

/** The core announcing settings applied (its own save's echo, or a reload after another process saved). */
async function outside(s: Settings) {
  mocks.listeners.get('steno://settings')?.(structuredClone(s));
  await settle();
}

const input = (id: string) => target.querySelector<HTMLInputElement>(`#${id}`)!;
async function type(id: string, value: string) {
  input(id).value = value;
  input(id).dispatchEvent(new Event('input', { bubbles: true }));
  await settle();
}
const button = (label: string) => [...target.querySelectorAll('button')].find((b) => b.textContent?.trim() === label);
const unsaved = () => !!target.querySelector('.unsaved');
const conflict = () => target.querySelector('[data-settings-conflict]');

let stored: Settings;
const changed = (f: (s: Settings) => void) => {
  const s = structuredClone(stored);
  f(s);
  return s;
};

beforeEach(async () => {
  target = document.createElement('div');
  document.body.appendChild(target);
  location.hash = '#/settings?section=profile';
  router.route = { path: '/settings', parts: ['settings'], query: { section: 'profile' } };
  stored = defaultSettings();
  mocks.listeners.clear();
  mocks.getSettings.mockReset().mockImplementation(async () => structuredClone(stored));
  mocks.saveSettings.mockReset().mockImplementation(async (s: Settings) => {
    stored = structuredClone(s);
    mocks.listeners.get('steno://settings')?.(structuredClone(stored));
    return structuredClone(stored);
  });
  toasts.list = [];
  components.push(mount(SettingsScreen, { target }));
  await settle();
});

afterEach(async () => {
  for (const c of components) await unmount(c);
  components = [];
  target.remove();
});

describe('settings changed elsewhere while the Settings screen is open', () => {
  it('shows them right away when nothing is being edited', async () => {
    expect(input('p-team').value).toBe('ORION');
    await outside(changed((s) => (s.profile.team = 'VEGA')));
    expect(input('p-team').value).toBe('VEGA');
    expect(unsaved()).toBe(false);
    expect(conflict()).toBeNull();
  });

  it('keeps the edits and takes the outside change of the other fields; saving writes both', async () => {
    await type('p-role', 'Développeuse front-end');
    const vocabulary = ['Pégase', 'Nova'];
    stored = changed((s) => {
      s.audio.vocabulary = vocabulary;
      s.profile.team = 'VEGA';
    });
    await outside(stored);
    expect(input('p-role').value).toBe('Développeuse front-end');
    expect(input('p-team').value).toBe('VEGA');
    expect(unsaved()).toBe(true);
    expect(conflict()).toBeNull();

    button('Enregistrer')!.click();
    await settle();
    const sent = mocks.saveSettings.mock.calls[0][0] as Settings;
    expect(sent.profile.role).toBe('Développeuse front-end');
    expect(sent.profile.team).toBe('VEGA');
    expect(sent.audio.vocabulary).toEqual(vocabulary);
  });

  it('cancelling the edits goes back to the outside values, not the stale ones', async () => {
    await type('p-role', 'Développeuse front-end');
    await outside(changed((s) => (s.profile.role = 'Architecte')));
    button('Annuler')!.click();
    await settle();
    expect(input('p-role').value).toBe('Architecte');
    expect(unsaved()).toBe(false);
  });

  it('warns when a field being edited also changed elsewhere, and "Recharger" shows the outside values', async () => {
    await type('p-team', 'LYRA');
    await type('p-role', 'Développeuse front-end');
    await outside(changed((s) => (s.profile.team = 'VEGA')));
    expect(input('p-team').value).toBe('LYRA');
    expect(conflict()?.textContent).toContain('Certains réglages que vous modifiez ont aussi changé ailleurs');

    button('Recharger')!.click();
    await settle();
    expect(input('p-team').value).toBe('VEGA');
    expect(input('p-role').value).toBe('Développeuse back-end');
    expect(unsaved()).toBe(false);
    expect(conflict()).toBeNull();
  });

  it('the warning goes away once the edits are saved', async () => {
    await type('p-team', 'LYRA');
    await outside(changed((s) => (s.profile.team = 'VEGA')));
    expect(conflict()).not.toBeNull();
    button('Enregistrer')!.click();
    await settle();
    expect(conflict()).toBeNull();
    expect(stored.profile.team).toBe('LYRA');
  });

  it("ignores the echo of its own save, even when it arrives before the save's answer", async () => {
    // The core trims the value, announces the saved settings, then answers the save.
    let answer = () => {};
    mocks.saveSettings.mockImplementation((s: Settings) => {
      stored = structuredClone(s);
      stored.profile.team = stored.profile.team.trim();
      mocks.listeners.get('steno://settings')?.(structuredClone(stored));
      return new Promise<Settings>((resolve) => (answer = () => resolve(structuredClone(stored))));
    });
    await type('p-team', 'LYRA ');
    button('Enregistrer')!.click();
    await settle();
    expect(conflict()).toBeNull();
    answer();
    await settle();
    expect(input('p-team').value).toBe('LYRA');
    expect(unsaved()).toBe(false);
    expect(conflict()).toBeNull();
  });
});
