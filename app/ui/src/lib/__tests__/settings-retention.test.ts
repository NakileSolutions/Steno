import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Settings } from '../types';
import { defaultSettings } from '../mock-data';
import { router } from '../router.svelte';
import { toasts } from '../ui.svelte';
import SettingsScreen from '../../routes/Settings.svelte';

// Settings → Confidentialité: the retention fields can be cleared to type a new number, and
// "Annuler" also undoes "Conserver indéfiniment" (#472).

const mocks = vi.hoisted(() => ({
  getSettings: vi.fn(),
  saveSettings: vi.fn(),
}));
vi.mock('../api', () => ({
  isTauri: false,
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onEvent: () => () => {},
  onResync: () => () => {},
  openExternal: () => {},
}));

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;
let stored: Settings;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const input = (id: string) => target.querySelector<HTMLInputElement>(`#${id}`);
const keepForever = () => [...target.querySelectorAll<HTMLLabelElement>('label.toggle')].find((l) => l.textContent?.includes('Conserver indéfiniment'))!.querySelector('input')!;
const button = (label: string) => [...target.querySelectorAll('button')].find((b) => b.textContent?.trim() === label);
const unsaved = () => !!target.querySelector('.unsaved');

/** Types in a field as the browser reports it: an emptied or invalid number field reads as "". */
async function type(el: HTMLInputElement, value: string) {
  el.value = value;
  el.dispatchEvent(new Event('input', { bubbles: true }));
  await settle();
}
/** Leaves the field (the browser fires `change` when its value was edited). */
async function leave(el: HTMLInputElement) {
  el.dispatchEvent(new Event('change', { bubbles: true }));
  el.blur();
  await settle();
}
async function save() {
  button('Enregistrer')!.click();
  await settle();
}

beforeEach(async () => {
  target = document.createElement('div');
  document.body.appendChild(target);
  location.hash = '#/settings?section=privacy';
  router.route = { path: '/settings', parts: ['settings'], query: { section: 'privacy' } };
  stored = defaultSettings();
  stored.privacy.transcript_retention_days = 90;
  stored.privacy.audio_retention_days = 7;
  mocks.getSettings.mockReset().mockImplementation(async () => structuredClone(stored));
  mocks.saveSettings.mockReset().mockImplementation(async (s: Settings) => {
    stored = structuredClone(s);
    return structuredClone(stored);
  });
  toasts.list = [];
  component = mount(SettingsScreen, { target });
  await settle();
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
});

describe('transcript retention field', () => {
  it('can be emptied to type a new number, without losing the field or the focus', async () => {
    const field = input('transcript-ret')!;
    expect(field.value).toBe('90');
    field.focus();
    await type(field, '');
    expect(input('transcript-ret')).toBe(field);
    expect(field.value).toBe('');
    expect(document.activeElement).toBe(field);
    await type(field, '30');
    await leave(field);
    expect(field.value).toBe('30');
    expect(unsaved()).toBe(true);
    await save();
    expect(mocks.saveSettings).toHaveBeenCalledTimes(1);
    expect(stored.privacy.transcript_retention_days).toBe(30);
  });

  it('takes back its value when left empty or below 1', async () => {
    const field = input('transcript-ret')!;
    field.focus();
    // Backspace twice: "9" on the way is not the value to come back to.
    await type(field, '9');
    await type(field, '');
    await leave(field);
    expect(field.value).toBe('90');
    expect(unsaved()).toBe(false);
    await type(field, '0');
    await leave(field);
    expect(field.value).toBe('1');
  });

  it('"Annuler" also undoes "Conserver indéfiniment"', async () => {
    const sw = keepForever();
    expect(sw.checked).toBe(false);
    sw.click();
    await settle();
    expect(sw.checked).toBe(true);
    expect(input('transcript-ret')).toBeNull();
    expect(unsaved()).toBe(true);
    button('Annuler')!.click();
    await settle();
    expect(keepForever().checked).toBe(false);
    expect(input('transcript-ret')?.value).toBe('90');
    expect(unsaved()).toBe(false);
  });

  it('turning "Conserver indéfiniment" off again brings back the last number', async () => {
    const field = input('transcript-ret')!;
    await type(field, '45');
    await leave(field);
    keepForever().click();
    await settle();
    keepForever().click();
    await settle();
    expect(input('transcript-ret')?.value).toBe('45');
  });
});

describe('audio retention field', () => {
  it('can be emptied while typing, and is restored or kept within 0 to 30 when left', async () => {
    const field = input('audio-ret')!;
    field.focus();
    await type(field, '');
    expect(field.value).toBe('');
    expect(document.activeElement).toBe(field);
    await leave(field);
    expect(field.value).toBe('7');
    field.focus();
    await type(field, '1');
    await type(field, '');
    await leave(field);
    expect(field.value).toBe('7');
    expect(unsaved()).toBe(false);
    await type(field, '50');
    await leave(field);
    expect(field.value).toBe('30');
    await save();
    expect(stored.privacy.audio_retention_days).toBe(30);
  });
});
