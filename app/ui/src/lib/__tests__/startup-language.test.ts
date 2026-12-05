// Language of the interface before the settings arrive (and when they never do).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Settings } from '../types';
import { createMockBackend } from '../mock';

const KEY = 'steno.language';

const { getSettings } = vi.hoisted(() => ({ getSettings: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  api: new Proxy({}, { get: (_, k: string) => (k === 'getSettings' ? getSettings : async () => null) }),
  onEvent: () => () => {},
}));

// Made-up settings from the fake backend.
const settings = await createMockBackend().invoke<Settings>('get_settings');

/** A system whose preferred languages are `langs`. */
function system(...langs: string[]) {
  vi.spyOn(navigator, 'languages', 'get').mockReturnValue(langs);
  vi.spyOn(navigator, 'language', 'get').mockReturnValue(langs[0]);
}

/** The i18n module as a freshly started window loads it. */
async function freshI18n() {
  vi.resetModules();
  return import('../i18n.svelte');
}

async function settle() {
  for (let i = 0; i < 4; i++) await new Promise((r) => setTimeout(r, 0));
}

beforeEach(() => {
  localStorage.clear();
  document.documentElement.lang = 'fr';
  getSettings.mockReset();
});

afterEach(() => localStorage.clear());

describe('language before the settings arrive', () => {
  it('follows an English system, like the `auto` setting', async () => {
    system('en-US', 'en');
    const { i18n, t } = await freshI18n();
    expect(i18n.lang).toBe('en');
    expect(document.documentElement.lang).toBe('en');
    expect(t('Réglages')).toBe('Settings');
  });

  it('follows a French system', async () => {
    system('fr-CA', 'en-US');
    const { i18n } = await freshI18n();
    expect(i18n.lang).toBe('fr');
    expect(document.documentElement.lang).toBe('fr');
  });

  it('starts in the language last saved in this browser', async () => {
    system('en-US');
    localStorage.setItem(KEY, 'fr');
    expect((await freshI18n()).i18n.lang).toBe('fr');

    system('fr-FR');
    localStorage.setItem(KEY, 'en');
    expect((await freshI18n()).i18n.lang).toBe('en');
  });

  it('a saved `auto` or an unknown value follows the system', async () => {
    system('en-GB');
    localStorage.setItem(KEY, 'auto');
    expect((await freshI18n()).i18n.lang).toBe('en');
    localStorage.setItem(KEY, 'de');
    expect((await freshI18n()).i18n.lang).toBe('en');
  });

  it('stays in the system language when `get_settings` fails', async () => {
    system('en-US');
    getSettings.mockRejectedValue('core not ready');
    const { i18n } = await freshI18n();
    const { loadPrefs } = await import('../prefs.svelte');
    loadPrefs();
    await settle();
    expect(getSettings).toHaveBeenCalled();
    expect(i18n.lang).toBe('en');
    expect(document.documentElement.lang).toBe('en');
  });

  it('the saved setting wins when it arrives, and is remembered for the next start', async () => {
    system('en-US');
    getSettings.mockResolvedValue({ ...settings, profile: { ...settings.profile, language: 'fr' } });
    const { i18n } = await freshI18n();
    expect(i18n.lang).toBe('en');
    const { loadPrefs } = await import('../prefs.svelte');
    loadPrefs();
    await settle();
    expect(i18n.lang).toBe('fr');
    expect(document.documentElement.lang).toBe('fr');
    expect(localStorage.getItem(KEY)).toBe('fr');
    expect((await freshI18n()).i18n.lang).toBe('fr');
  });
});
