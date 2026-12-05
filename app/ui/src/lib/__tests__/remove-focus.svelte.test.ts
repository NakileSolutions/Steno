import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ContextFile, Meeting, MeetingContext, MeetingDetail, Note, Participant, Repo, Segment } from '../types';
import { defaultSettings } from '../mock-data';
import { live } from '../live.svelte';
import { dialogs, toasts } from '../ui.svelte';
import { refocusAfterRemoval } from '../refocus';
import TagInput from '../components/TagInput.svelte';
import ParticipantsEditor from '../components/ParticipantsEditor.svelte';
import ContextEditor from '../components/ContextEditor.svelte';
import NotesTab from '../../routes/meeting/NotesTab.svelte';
import TranscriptTab from '../../routes/meeting/TranscriptTab.svelte';
import Live from '../../routes/Live.svelte';
import ReposSection from '../../routes/settings/ReposSection.svelte';
import CallApps from '../../routes/settings/CallApps.svelte';

// Removing an item from a list with the button inside it (issue #305): the focus goes to the
// same button of the next item, else of the previous one, else to the list's "add" control,
// never to <body> (the next Tab would restart from the top of the window).

const mocks = vi.hoisted(() => ({
  listRepos: vi.fn(),
  getParticipants: vi.fn(),
  setParticipants: vi.fn(),
  getMeetingContext: vi.fn(),
  getTranscript: vi.fn(),
}));
vi.mock('../api', () => ({
  isTauri: false,
  api: new Proxy({}, {
    get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : k === 'listReportTemplates' || k === 'listProjects' ? async () => [] : async () => null),
  }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const meeting: Meeting = {
  id: 'synthetic-meeting', title: 'Synthetic meeting', title_source: 'user',
  started_at: '2026-01-01T00:00:00Z', ended_at: null, status: 'live', confidential: false,
  agent_provider: null, correlation: 'off', call_app: null, project_id: null,
};
const sentence = (id: number, text: string): Segment => ({
  id, meeting_id: meeting.id, seq: id, ts: meeting.started_at, t0: id, t1: id + 1,
  channel: 'me', speaker: 'Moi', text, private: false, is_echo: false, request_id: null,
});
const note = (id: number, text: string): Note => ({ id, meeting_id: meeting.id, ts: meeting.started_at, text, source: 'user' });
const repo = (id: number, label: string): Repo => ({ id, label, path: `/home/demo/code/${label}`, use_live: true, use_correlation: true, exclude_globs: '' });
const file = (id: number, name: string): ContextFile => ({
  id, meeting_id: meeting.id, name, kind: 'texte', size: 120, chars: 120, truncated: false, added_at: meeting.started_at,
});

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  for (const m of Object.values(mocks)) m.mockReset();
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
  Object.defineProperty(HTMLElement.prototype, 'scrollTo', { value: () => {}, configurable: true });
  Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', { value: () => {}, configurable: true });
});
afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
  document.body.innerHTML = '';
  toasts.list = [];
  dialogs.current = null;
  live.s = { ...live.s, meeting: null, state: 'idle' };
  vi.unstubAllGlobals();
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollTo');
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollIntoView');
});

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const byLabel = (label: string) => target.querySelector<HTMLElement>(`[aria-label="${label}"]`);
const focused = () => document.activeElement as HTMLElement | null;

/** Focuses the button (as a keyboard user does), activates it and confirms its dialog if any. */
async function press(el: HTMLElement | null) {
  expect(el).not.toBeNull();
  el!.focus();
  el!.click();
  await settle();
  if (dialogs.current) {
    dialogs.current.resolve(true);
    dialogs.current = null;
    await settle();
  }
}

describe('refocusAfterRemoval', () => {
  function list(n: number) {
    const ul = document.createElement('ul');
    for (let i = 0; i < n; i++) ul.insertAdjacentHTML('beforeend', `<li><button data-remove>${i}</button></li>`);
    target.appendChild(ul);
    return ul;
  }

  it('focuses the item now at the removed index, else the last one, else the fallback', async () => {
    const ul = list(3);
    const add = document.createElement('input');
    target.appendChild(add);
    ul.children[1].remove();
    await refocusAfterRemoval(ul, '[data-remove]', 1, add);
    expect(focused()?.textContent).toBe('2');
    ul.children[1].remove();
    await refocusAfterRemoval(ul, '[data-remove]', 1, add);
    expect(focused()?.textContent).toBe('0');
    ul.children[0].remove();
    await refocusAfterRemoval(ul, '[data-remove]', 0, add);
    expect(focused()).toBe(add);
  });

  it('leaves the focus alone when it is still in the page', async () => {
    const ul = list(2);
    const elsewhere = document.createElement('input');
    target.appendChild(elsewhere);
    elsewhere.focus();
    ul.children[0].remove();
    await refocusAfterRemoval(ul, '[data-remove]', 0);
    expect(focused()).toBe(elsewhere);
  });
});

describe('removing an item keeps the focus in the list', () => {
  it('a word of a tag list', async () => {
    component = mount(TagInput, { target, props: { values: ['alpha', 'beta'], label: 'Vocabulaire' } });
    flushSync();
    await press(byLabel('Retirer alpha'));
    expect(focused()).toBe(byLabel('Retirer beta'));
    await press(byLabel('Retirer beta'));
    expect(focused()).toBe(byLabel('Vocabulaire : ajouter'));
  });

  it('a note', async () => {
    const detail = $state({ meeting, notes: [note(1, 'First synthetic note'), note(2, 'Second synthetic note')] } as unknown as MeetingDetail);
    component = mount(NotesTab, { target, props: { detail } });
    flushSync();
    const deletes = () => [...target.querySelectorAll<HTMLElement>('[aria-label="Supprimer la note"]')];
    await press(deletes()[0]);
    expect(deletes()).toHaveLength(1);
    expect(focused()).toBe(deletes()[0]);
    await press(deletes()[0]);
    expect(deletes()).toHaveLength(0);
    expect(focused()).toBe(byLabel('Nouvelle note'));
  });

  it('a participant', async () => {
    const people: Participant[] = [
      { name: 'Alex Martin', email: null, source: 'manual' },
      { name: 'Sam Petit', email: null, source: 'manual' },
    ];
    mocks.getParticipants.mockResolvedValue(people);
    mocks.setParticipants.mockImplementation(async (_id: string, next: Participant[]) => next);
    component = mount(ParticipantsEditor, { target, props: { meetingId: meeting.id } });
    await settle();
    await press(byLabel('Retirer Sam Petit'));
    expect(focused()).toBe(byLabel('Retirer Alex Martin'));
    await press(byLabel('Retirer Alex Martin'));
    expect(focused()).toBe(byLabel('Nom du participant'));
  });

  it('a document of the meeting context', async () => {
    const ctx = { text: '', template: null, files: [file(1, 'agenda.txt'), file(2, 'budget.csv')] } as unknown as MeetingContext;
    mocks.getMeetingContext.mockImplementation(async () => structuredClone(ctx));
    component = mount(ContextEditor, { target, props: { meetingId: meeting.id } });
    await settle();
    await press(byLabel('Retirer agenda.txt'));
    expect(focused()).toBe(byLabel('Retirer budget.csv'));
    await press(byLabel('Retirer budget.csv'));
    expect(focused()?.textContent?.trim()).toBe('Ajouter des documents');
  });

  it('a readable folder', async () => {
    mocks.listRepos.mockResolvedValue([repo(1, 'web'), repo(2, 'api')]);
    component = mount(ReposSection, { target });
    await settle();
    await press(byLabel('Retirer web'));
    expect(focused()).toBe(byLabel('Retirer api'));
    await press(byLabel('Retirer api'));
    expect(focused()?.textContent?.trim()).toBe('Ajouter un dossier…');
  });

  it('an added call app', async () => {
    const settings = $state(defaultSettings());
    settings.audio.call_apps.push(
      { id: 'chat-one', name: 'Chat One', bundles: ['com.example.one'], enabled: true, browser: false },
      { id: 'chat-two', name: 'Chat Two', bundles: ['com.example.two'], enabled: true, browser: false },
    );
    component = mount(CallApps, { target, props: { settings } });
    flushSync();
    await press(byLabel('Supprimer Chat One'));
    expect(focused()).toBe(byLabel('Supprimer Chat Two'));
    await press(byLabel('Supprimer Chat Two'));
    expect(focused()?.textContent?.trim()).toBe('Ajouter une app');
  });

  for (const view of ['meeting', 'live'] as const) {
    it(`a sentence of the ${view} transcript`, async () => {
      mocks.getTranscript.mockImplementation(async () => [sentence(1, 'Synthetic sentence one'), sentence(2, 'Synthetic sentence two')]);
      live.s = { ...live.s, meeting, state: 'listening' };
      if (view === 'live') component = mount(Live, { target });
      else {
        const detail = { meeting, speakers: [], requests: [], notes: [] } as unknown as MeetingDetail;
        component = mount(TranscriptTab, { target, props: { detail } });
      }
      await settle();
      const trash = () => [...target.querySelectorAll<HTMLElement>('[aria-label="Supprimer cette phrase"]')];
      expect(trash()).toHaveLength(2);
      await press(trash()[0]);
      expect(trash()).toHaveLength(1);
      expect(focused()).toBe(trash()[0]);
      await press(trash()[0]);
      expect(trash()).toHaveLength(0);
      expect(focused()).not.toBe(document.body);
      expect(target.contains(focused())).toBe(true);
    });
  }
});
