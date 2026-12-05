import { createRawSnippet, flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting, MeetingDetail, Settings } from '../types';
import { createMockBackend } from '../mock';
import { live } from '../live.svelte';
import { prefs } from '../prefs.svelte';
import { router } from '../router.svelte';
import { setLang, splitPlaceholders } from '../i18n.svelte';
import Live from '../../routes/Live.svelte';
import Meetings from '../../routes/Meetings.svelte';
import Onboarding from '../../routes/Onboarding.svelte';
import RequestsTab from '../../routes/meeting/RequestsTab.svelte';
import Translated from '../components/Translated.svelte';

// Made-up settings from the fake backend, read before `api` is mocked below.
const settings = await createMockBackend().invoke<Settings>('get_settings');

const meeting: Meeting = {
  id: 'synthetic-meeting', title: 'Synthetic meeting', title_source: 'user',
  started_at: '2026-01-01T00:00:00Z', ended_at: null, status: 'live', confidential: false,
  agent_provider: null, correlation: 'off', call_app: null, project_id: null,
};

const known = vi.hoisted(() => {
  const answers: Record<string, (...a: unknown[]) => Promise<unknown>> = {
    getTranscript: async () => [],
    getMeeting: async () => ({ speakers: [], requests: [] }),
    listProjects: async () => [],
    listMeetings: async () => [],
    detectAgents: async () => [],
    listRepos: async () => [],
    // One connector: with none, the step would ask again and again.
    refreshConnectors: async () => [{ id: 1, provider: 'claude', name: 'demo-tracker', status: 'connected', detected_at: '2026-01-01T00:00:00Z',
      use_live: false, use_correlation: false, write_blockable: true }],
    checkWakeWord: async () => ({ errors: [], warnings: [] }),
    saveSettings: async (s) => s,
  };
  return answers;
});
known.getSettings = async () => structuredClone(settings);
vi.mock('../api', () => ({
  isTauri: false,
  // Every other call answers nothing.
  api: new Proxy({}, { get: (_, k: string) => known[k] ?? (async () => null) }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

let component: ReturnType<typeof mount> | undefined;
let target: HTMLElement;

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
  vi.stubGlobal('requestAnimationFrame', () => 0);
  vi.stubGlobal('cancelAnimationFrame', () => {});
  Object.defineProperty(HTMLElement.prototype, 'scrollTo', { value: () => {}, configurable: true });
  prefs.wake = 'Ada';
  prefs.searchVerbs = ['cherche', 'search'];
  prefs.noteVerbs = ['note', 'take a note'];
});
afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target.remove();
  live.s = { ...live.s, meeting: null, state: 'idle' };
  prefs.wake = 'Sténo';
  prefs.searchVerbs = [];
  prefs.noteVerbs = [];
  setLang('fr');
  vi.unstubAllGlobals();
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollTo');
});

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const text = (sel: string) => target.querySelector(sel)?.textContent?.replace(/\s+/g, ' ').trim();

describe('voice hints use the configured wake word', () => {
  it('Live: the ask hint names the wake word and verbs', async () => {
    live.s = { ...live.s, meeting, state: 'listening' };
    component = mount(Live, { target });
    await settle();
    expect(text('form.ask p.tiny')).toBe('Ou à voix haute : « Ada, cherche… », « Ada, note… »');
  });

  it('Live, in English', async () => {
    setLang('en');
    live.s = { ...live.s, meeting, state: 'listening' };
    component = mount(Live, { target });
    await settle();
    expect(text('form.ask p.tiny')).toBe('Or out loud: “Ada, search…”, “Ada, take a note…”');
  });

  it('Requests tab: the empty state names the wake word', async () => {
    const detail: MeetingDetail = { meeting, speakers: [], requests: [], report: null, report_versions: [], refs: [],
      notes: [], actions: [], decisions: [], drafts: [] };
    component = mount(RequestsTab, { target, props: { detail } });
    await settle();
    expect(text('.empty p')).toBe('Pendant une réunion, dites « Ada, cherche… » ou tapez votre question.');
    setLang('en');
    flushSync();
    expect(text('.empty p')).toBe('During a meeting, say “Ada, search…” or type your question.');
  });
});

describe('sentences with markup are translated whole', () => {
  it('splitPlaceholders cuts a translated sentence on its {markers}', () => {
    expect(splitPlaceholders('Use {slash} to search, {arrows} to browse.')).toEqual([
      'Use ', { key: 'slash' }, ' to search, ', { key: 'arrows' }, ' to browse.',
    ]);
    expect(splitPlaceholders('{a}{b}')).toEqual([{ key: 'a' }, { key: 'b' }]);
    expect(splitPlaceholders('No marker')).toEqual(['No marker']);
  });

  it('Translated renders each marker with the snippet of the same name', () => {
    const kbd = (k: string) => createRawSnippet(() => ({ render: () => `<kbd>${k}</kbd>` }));
    component = mount(Translated, { target, props: { text: 'Use {slash} to search, {missing} stays.', slash: kbd('/') } });
    flushSync();
    expect(target.innerHTML.replace(/<!---->/g, '')).toBe('Use <kbd>/</kbd> to search, {missing} stays.');
  });

  it('Meetings: the keyboard hint is one sentence around the keys', async () => {
    location.hash = '#/meetings';
    router.route = { path: '/meetings', parts: ['meetings'], query: {} };
    setLang('en');
    component = mount(Meetings, { target });
    await settle();
    const hint = target.querySelector('.detailpane .empty p')!;
    expect(hint.innerHTML.replace(/<!---->/g, '')).toBe('Use <kbd>/</kbd> to search, <kbd>↑</kbd> <kbd>↓</kbd> to browse the list.');
  });

  it('Onboarding: the wake word hint is one sentence around the wake word', async () => {
    location.hash = '#/onboarding';
    router.route = { path: '/onboarding', parts: ['onboarding'], query: {} };
    component = mount(Onboarding, { target });
    await settle();
    // Permissions, agent, repositories, connectors, then the wake word.
    for (let i = 0; i < 4; i++) {
      [...target.querySelectorAll('button')].find((b) => b.textContent?.trim() === 'Suivant')!.click();
      await settle();
    }
    const lead = target.querySelector('main p.lead')!;
    expect([...lead.querySelectorAll('strong')].map((s) => s.textContent)).toEqual(['Sténo', 'Sténo']);
    expect(lead.textContent).toBe(
      'Pendant l’écoute, dites « Sténo, cherche… » pour lancer une recherche, et « Sténo, arrête l’écoute » pour terminer la réunion. Seul votre micro peut le déclencher.',
    );
    // Saving each step applies the saved language: switch afterwards.
    setLang('en');
    flushSync();
    expect([...lead.querySelectorAll('strong')].map((s) => s.textContent)).toEqual(['Sténo', 'Sténo']);
    expect(lead.textContent).toBe(
      'While listening, say “Sténo, search…” to run a search, and “Sténo, stop listening” to end the meeting. Only your microphone can trigger it.',
    );
  });
});
