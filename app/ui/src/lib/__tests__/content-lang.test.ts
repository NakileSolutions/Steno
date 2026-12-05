import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting, MeetingDetail, ProjectSummary, Segment } from '../types';
import { live } from '../live.svelte';
import { prefs } from '../prefs.svelte';
import { projects } from '../projects.svelte';
import { reportLanguage, spokenLanguage } from '../contentLang.svelte';
import Live from '../../routes/Live.svelte';
import TranscriptTab from '../../routes/meeting/TranscriptTab.svelte';
import ReportTab from '../../routes/meeting/ReportTab.svelte';

const bus = vi.hoisted(() => ({ transcript: [] as Segment[], projects: [] as ProjectSummary[] }));
vi.mock('../api', () => ({
  isTauri: false,
  openExternal: async () => {},
  api: new Proxy(
    {},
    {
      get: (_, k: string) => {
        if (k === 'getTranscript') return async () => bus.transcript;
        if (k === 'listProjects') return async () => bus.projects;
        if (k === 'getMeeting') return async () => ({ speakers: [], requests: [] });
        if (k === 'getMeetingContext') return async () => ({ meeting_id: 'synthetic-orbit', text: '', template: null, files: [], report_at: null });
        if (k === 'suggestProject' || k === 'getSettings') return async () => null;
        return async () => [];
      },
    },
  ),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

function project(language: string | null): ProjectSummary {
  return {
    id: 3, name: 'Orbit', context: '', template: null, archived: false, created_at: '2026-01-01T00:00:00Z', updated_at: null,
    language, meeting_count: 1, open_actions: 0, last_meeting_at: null, next_meeting_at: null,
  };
}

const meeting: Meeting = {
  id: 'synthetic-orbit', title: 'Orbit weekly', title_source: 'user', started_at: '2026-01-01T10:00:00Z', ended_at: null,
  status: 'live', confidential: false, agent_provider: null, correlation: 'off', call_app: null, project_id: 3,
};
const segment: Segment = {
  id: 1, meeting_id: meeting.id, seq: 1, ts: meeting.started_at, t0: 1, t1: 3, channel: 'them', speaker: 'Eux-1',
  text: 'We agreed to ship on Friday', private: false, is_echo: false, request_id: null,
};

function detail(m: Meeting = meeting): MeetingDetail {
  return {
    meeting: m, speakers: [], requests: [], refs: [], decisions: [], actions: [], drafts: [], notes: [],
    report: { meeting_id: m.id, markdown: '# Orbit weekly\n\n## Summary\n- Ship on Friday\n', generated_at: '2026-01-01T11:00:00Z', provider: null, model: null, correlated: false, version: 1 },
    report_versions: [{ version: 1, generated_at: '2026-01-01T11:00:00Z', correlated: false }],
  };
}

describe('content language', () => {
  it('is the project language, else a forced retranscription language, else none', () => {
    expect(spokenLanguage('en', 'de')).toBe('en');
    expect(spokenLanguage(null, 'de')).toBe('de');
    expect(spokenLanguage(undefined, 'pl')).toBe('pl');
    // `auto` is the interface language (the document's) and `off` the live one (the same).
    expect(spokenLanguage(null, 'auto')).toBeUndefined();
    expect(spokenLanguage(null, 'off')).toBeUndefined();
    expect(spokenLanguage(null, undefined)).toBeUndefined();
    expect(spokenLanguage('not a code', 'auto')).toBeUndefined();
  });

  it('marks the report with the project language only (it is otherwise written in the interface language)', () => {
    expect(reportLanguage('es')).toBe('es');
    expect(reportLanguage(null)).toBeUndefined();
  });
});

describe('lang attribute on spoken content', () => {
  let target: HTMLElement;
  let component: ReturnType<typeof mount> | undefined;

  beforeEach(() => {
    vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
    vi.stubGlobal('requestAnimationFrame', () => 0);
    vi.stubGlobal('cancelAnimationFrame', () => {});
    Object.defineProperty(HTMLElement.prototype, 'scrollTo', { value: () => {}, configurable: true });
    target = document.createElement('div');
    document.body.appendChild(target);
    bus.transcript = [segment];
  });
  afterEach(async () => {
    if (component) await unmount(component);
    component = undefined;
    target.remove();
    bus.transcript = [];
    bus.projects = [];
    projects.list = [];
    prefs.finalTranscription = 'auto';
    live.s = { ...live.s, meeting: null, state: 'idle' };
    vi.unstubAllGlobals();
    Reflect.deleteProperty(HTMLElement.prototype, 'scrollTo');
  });

  async function settle() {
    for (let i = 0; i < 6; i++) await tick();
    flushSync();
  }

  function setup(language: string | null, finalTranscription = 'auto') {
    bus.projects = [project(language)];
    projects.list = [project(language)];
    prefs.finalTranscription = finalTranscription;
  }

  const sentence = () => [...target.querySelectorAll('.text')].find((p) => p.textContent?.includes(segment.text));

  it('transcript sentences carry the project language', async () => {
    setup('en');
    component = mount(TranscriptTab, { target, props: { detail: detail() } });
    await settle();
    expect(sentence()?.getAttribute('lang')).toBe('en');
    // The interface around them (delete button, time) keeps the document language.
    expect(target.querySelector('ol.segs')?.hasAttribute('lang')).toBe(false);
  });

  it('transcript sentences carry a forced retranscription language when the project sets none', async () => {
    setup(null, 'de');
    component = mount(TranscriptTab, { target, props: { detail: detail() } });
    await settle();
    expect(sentence()?.getAttribute('lang')).toBe('de');
  });

  it('transcript sentences have no lang when the spoken language is unknown', async () => {
    setup(null, 'auto');
    component = mount(TranscriptTab, { target, props: { detail: detail() } });
    await settle();
    expect(sentence()).toBeTruthy();
    expect(sentence()?.hasAttribute('lang')).toBe(false);
  });

  it('live transcript sentences carry the project language', async () => {
    setup('en');
    live.s = { ...live.s, meeting, state: 'listening' };
    component = mount(Live, { target });
    await settle();
    expect(sentence()?.getAttribute('lang')).toBe('en');
  });

  it('the report carries the project language, and none without one', async () => {
    setup('en', 'de');
    component = mount(ReportTab, { target, props: { detail: detail({ ...meeting, status: 'done' }), reload: async () => {} } });
    await settle();
    expect(target.querySelector('article.report')?.getAttribute('lang')).toBe('en');
    await unmount(component);
    component = undefined;

    setup(null, 'de');
    component = mount(ReportTab, { target, props: { detail: detail({ ...meeting, status: 'done' }), reload: async () => {} } });
    await settle();
    expect(target.querySelector('article.report')).toBeTruthy();
    expect(target.querySelector('article.report')?.hasAttribute('lang')).toBe(false);
  });
});
