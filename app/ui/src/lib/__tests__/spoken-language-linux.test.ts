import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ProjectDetail, Settings } from '../types';
import { defaultSettings } from '../mock-data';
import { i18n } from '../i18n.svelte';
import { SPOKEN_LANGUAGES, cannotRetranscribe, transcriptionLanguages } from '../languages';
import { router } from '../router.svelte';
import AudioSection from '../../routes/settings/AudioSection.svelte';
import ProjectPage from '../../routes/ProjectDetail.svelte';

// On Linux the end-of-meeting model only transcribes French, English, Spanish and German
// (issue #168): Settings only offers those, and a language it cannot use says so.

vi.mock('../platform', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../platform')>()),
  platform: 'linux',
  isLinux: true,
  isMac: false,
}));

const mocks = vi.hoisted(() => ({ getProject: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  openExternal: () => {},
  api: new Proxy(
    {},
    {
      get: (_, k: string) =>
        k in mocks
          ? mocks[k as keyof typeof mocks]
          : async () => (k === 'getSettings' ? {} : k === 'projectBrief' || k === 'liveState' || k === 'getPermissions' ? null : k === 'listAudioDevices' ? { inputs: [] } : []),
    },
  ),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const NOTICE = 'Sous Linux, la retranscription de fin de réunion ne se fait qu’en français';

let components: ReturnType<typeof mount>[] = [];
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  i18n.lang = 'fr';
});

afterEach(async () => {
  for (const c of components) await unmount(c);
  components = [];
  target.remove();
});

describe('transcription languages', () => {
  it('offers only the languages of the Linux model on Linux', () => {
    expect(transcriptionLanguages(true).map(([c]) => c)).toEqual(['fr', 'en', 'es', 'de']);
    expect(transcriptionLanguages(false).map(([c]) => c)).toEqual(SPOKEN_LANGUAGES.map(([c]) => c));
  });

  it('flags only a language the Linux model cannot use', () => {
    expect(cannotRetranscribe('it', true)).toBe(true);
    expect(cannotRetranscribe('pl', true)).toBe(true);
    expect(cannotRetranscribe('it', false)).toBe(false);
    for (const v of ['fr', 'de', 'auto', 'off', '', null, undefined]) expect(cannotRetranscribe(v, true)).toBe(false);
  });
});

describe('Settings → Audio on Linux', () => {
  it('offers only French, English, Spanish and German', async () => {
    const settings = defaultSettings() as Settings;
    settings.audio.final_transcription = 'auto';
    components.push(mount(AudioSection, { target, props: { settings } }));
    await settle();
    const select = target.querySelector<HTMLSelectElement>('#final-tr')!;
    expect([...select.options].map((o) => o.value)).toEqual(['auto', 'off', 'fr', 'en', 'es', 'de']);
    expect(target.textContent).not.toContain(NOTICE);
  });

  it('keeps a saved language the model cannot use, and says the live transcript is kept', async () => {
    const settings = defaultSettings() as Settings;
    settings.audio.final_transcription = 'it';
    components.push(mount(AudioSection, { target, props: { settings } }));
    await settle();
    const select = target.querySelector<HTMLSelectElement>('#final-tr')!;
    expect(select.value).toBe('it');
    expect(target.textContent).toContain(NOTICE);
  });
});

describe('project page on Linux', () => {
  it('still offers every language (it sets the summary language) and warns about re-transcription', async () => {
    mocks.getProject.mockResolvedValue({
      id: 8, name: 'Synthetic Atlas', context: '', template: null, language: 'it', archived: false,
      created_at: '2026-11-01T09:00:00Z', updated_at: null, files: [], doc_chars: 0, doc_limit: 100_000,
      status: null, status_job: null, check_job: null,
    } as unknown as ProjectDetail);
    router.route = { path: '/projects/8', parts: ['projects', '8'], query: { tab: 'context' } };
    components.push(mount(ProjectPage, { target, props: { id: 8 } }));
    await settle();
    const select = target.querySelector<HTMLSelectElement>('#plang-8')!;
    expect(select.value).toBe('it');
    expect([...select.options].map((o) => o.value)).toContain('nl');
    expect(target.textContent).toContain(NOTICE);
  });
});
