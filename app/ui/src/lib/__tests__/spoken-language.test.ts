import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ProjectDetail, Settings } from '../types';
import { defaultSettings } from '../mock-data';
import { i18n } from '../i18n.svelte';
import { languageName, unlistedLanguage, SPOKEN_LANGUAGES } from '../languages';
import { router } from '../router.svelte';
import AudioSection from '../../routes/settings/AudioSection.svelte';
import ProjectPage from '../../routes/ProjectDetail.svelte';

// A spoken language the core accepts but the UI list does not offer (a settings import with
// `final_transcription = "pl"`, a project template with `language = "sv"`) is shown as such,
// not as an empty select (issue #441).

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

let components: ReturnType<typeof mount>[] = [];
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const selectedText = (s: HTMLSelectElement) => s.options[s.selectedIndex]?.textContent?.trim();

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  i18n.lang = 'fr';
});

afterEach(async () => {
  for (const c of components) await unmount(c);
  components = [];
  target.remove();
  i18n.lang = 'fr';
});

describe('languages', () => {
  it('names an offered language with its translated label', () => {
    expect(languageName('de')).toBe('Allemand');
    i18n.lang = 'en';
    expect(languageName('de')).toBe('German');
  });

  it('names any other language in the interface language, capitalized', () => {
    expect(languageName('pl')).toBe('Polonais');
    i18n.lang = 'en';
    expect(languageName('sv')).toBe('Swedish');
  });

  it('falls back to the code itself for a malformed one', () => {
    expect(languageName('not a code')).toBe('not a code');
  });

  it('reports a saved language the list does not offer', () => {
    expect(unlistedLanguage('pl', SPOKEN_LANGUAGES)).toBe('pl');
    expect(unlistedLanguage('fr', SPOKEN_LANGUAGES)).toBeNull();
    expect(unlistedLanguage(null, SPOKEN_LANGUAGES)).toBeNull();
    expect(unlistedLanguage('', SPOKEN_LANGUAGES)).toBeNull();
  });
});

describe('Settings → Audio', () => {
  it('shows an imported final transcription language outside the list', async () => {
    const settings = defaultSettings() as Settings;
    settings.audio.final_transcription = 'pl';
    components.push(mount(AudioSection, { target, props: { settings } }));
    await settle();
    const select = target.querySelector<HTMLSelectElement>('#final-tr')!;
    expect(select.value).toBe('pl');
    expect(selectedText(select)).toBe('Polonais');
  });

  it('adds no extra option for an offered value', async () => {
    const settings = defaultSettings() as Settings;
    settings.audio.final_transcription = 'off';
    components.push(mount(AudioSection, { target, props: { settings } }));
    await settle();
    const select = target.querySelector<HTMLSelectElement>('#final-tr')!;
    expect(select.value).toBe('off');
    expect(select.options).toHaveLength(SPOKEN_LANGUAGES.length + 2);
  });
});

describe('project page', () => {
  it('shows a project language set by a template outside the list', async () => {
    mocks.getProject.mockResolvedValue({
      id: 7, name: 'Synthetic Nova', context: '', template: null, language: 'sv', archived: false,
      created_at: '2026-11-01T09:00:00Z', updated_at: null, files: [], doc_chars: 0, doc_limit: 100_000,
      status: null, status_job: null, check_job: null,
    } as unknown as ProjectDetail);
    router.route = { path: '/projects/7', parts: ['projects', '7'], query: { tab: 'context' } };
    components.push(mount(ProjectPage, { target, props: { id: 7 } }));
    await settle();
    expect(target.textContent).toContain('Langue : Suédois');
    const select = target.querySelector<HTMLSelectElement>('#plang-7')!;
    expect(select.value).toBe('sv');
    expect(selectedText(select)).toBe('Suédois');
  });
});
