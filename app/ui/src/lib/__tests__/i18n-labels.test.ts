import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Request, Settings } from '../types';
import { setLang } from '../i18n.svelte';
import { defaultSettings } from '../mock-data';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import RequestCard from '../components/RequestCard.svelte';
import UpdatesSection from '../../routes/settings/UpdatesSection.svelte';
import AudioSection from '../../routes/settings/AudioSection.svelte';
import MeetingDetailView from '../../routes/MeetingDetail.svelte';

// French texts that read the same in two places but not in English (issue #426): each
// screen shows its own English label, whatever order the dictionaries are merged in.

const ID = 'm-426';
vi.mock('../api', () => ({
  isTauri: false,
  // Every call answers nothing, except the meeting the detail screen opens.
  api: new Proxy(
    {},
    {
      get: (_, k: string) =>
        k === 'getMeeting'
          ? async () => ({
              meeting: {
                id: 'm-426', title: 'Synthetic weekly sync', title_source: null, started_at: '2026-11-24T10:00:00+01:00',
                ended_at: '2026-11-24T10:30:00+01:00', status: 'done', confidential: false, agent_provider: null,
                correlation: 'off', call_app: null, project_id: null,
              },
              speakers: [], notes: [], requests: [], report: null, report_versions: [], refs: [],
              decisions: [], actions: [], drafts: [],
            })
          : async () => null,
    },
  ),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const request = (intent: Request['intent']): Request => ({
  id: 'r-1', meeting_id: ID, created_at: '2026-11-24T10:05:00+01:00', origin: 'voice', intent,
  query: 'that the synthetic invoice was sent', context_seconds: 30, tier: 'quick', status: 'done',
  started_at: '2026-11-24T10:05:00+01:00', finished_at: '2026-11-24T10:05:04+01:00', error: null,
  summary: null, answer_md: 'Yes.', tools_used: [],
});

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

beforeEach(() => {
  setLang('en');
  target = document.createElement('div');
  document.body.appendChild(target);
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
  setLang('fr');
});

const text = (selector: string) => [...target.querySelectorAll(selector)].map((e) => e.textContent?.trim());

describe('English labels of French homonyms', () => {
  it('titles a "check" request "Check", not "Checking for updates"', async () => {
    component = mount(RequestCard, { target, props: { req: request('check') } });
    await settle();
    expect(target.querySelector('.intent')?.textContent?.trim()).toBe('Check');
  });

  it('labels the update check setting "Checking for updates"', async () => {
    const settings: Settings = defaultSettings();
    component = mount(UpdatesSection, { target, props: { settings } });
    await settle();
    expect(text('.field-label')).toContainEqual(expect.stringMatching(/^Checking for updates/));
  });

  it('names the meeting tab "Transcript" and the audio settings group "Transcription"', async () => {
    router.route = { path: `/meetings/${ID}`, parts: ['meetings', ID], query: { tab: 'report' } };
    projects.list = [];
    projects.loaded = true;
    component = mount(MeetingDetailView, { target, props: { id: ID } });
    await settle();
    expect(text('[role="tab"]')).toContain('Transcript');
    await unmount(component);

    component = mount(AudioSection, { target, props: { settings: defaultSettings() } });
    await settle();
    expect(text('h2.group-title')).toContain('Transcription');
  });
});
