import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Settings } from '../types';
import { defaultSettings } from '../mock-data';
import { setLang } from '../i18n.svelte';
import VoiceSection from '../../routes/settings/VoiceSection.svelte';

// Settings → Voice: the "verbs by intent" hint gives its example stop command in the interface
// language, from the configured stop verbs (#430).

vi.mock('../api', () => ({
  isTauri: false,
  api: new Proxy({}, { get: (_, k: string) => async () => (k === 'listAudioDevices' ? { inputs: [], outputs: [] } : null) }),
  onEvent: () => () => {},
  onResync: () => () => {},
  openExternal: () => {},
}));

let target: HTMLElement | null = null;
let screen: ReturnType<typeof mount> | null = null;

afterEach(async () => {
  if (screen) await unmount(screen);
  screen = null;
  target?.remove();
  target = null;
  setLang('fr');
});

async function hint(lang: 'fr' | 'en', stop: string[]): Promise<string> {
  setLang(lang);
  const settings: Settings = defaultSettings();
  settings.voice.wake_word = 'Orion';
  settings.voice.verbs.stop = stop;
  target = document.createElement('div');
  document.body.appendChild(target);
  screen = mount(VoiceSection, { target, props: { settings, ensureSaved: async () => {} } });
  await tick();
  flushSync();
  // The hint sits next to the "verbs by intent" fields.
  const field = target.querySelector('.field-body.verbs')?.closest('.field');
  return field?.querySelector('.field-label .hint')?.textContent ?? '';
}

// Both languages, French first: the core's default list.
const BILINGUAL = ["arrête l'écoute", 'termine la réunion', 'stop listening', 'end the meeting'];

describe('Voice settings: example stop command', () => {
  it('uses an English stop verb when the interface is in English', async () => {
    const text = await hint('en', BILINGUAL);
    expect(text).toContain('“Orion, stop listening”');
    expect(text).not.toContain('arrête');
  });

  it('keeps a French stop verb when the interface is in French', async () => {
    expect(await hint('fr', BILINGUAL)).toContain('« Orion, arrête l’écoute »');
  });

  it('shows the verb the user configured', async () => {
    expect(await hint('en', ['halt the notes'])).toContain('“Orion, halt the notes”');
  });
});
