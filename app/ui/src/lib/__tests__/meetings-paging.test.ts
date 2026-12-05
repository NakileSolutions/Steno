import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { MeetingFilter, MeetingSummary } from '../types';
import type { MeetingStore } from '../mock-data';
import type { Backend } from '../api';
import { createMockBackend } from '../mock';
import { router } from '../router.svelte';
import { setLang } from '../i18n.svelte';
import Meetings from '../../routes/Meetings.svelte';

/** Meetings in the fake backend: its own two weekly meetings, plus the ones seeded below. */
const COUNT = 250;
const SEEDED = COUNT - 2;
const mocks = vi.hoisted(() => ({ listMeetings: vi.fn() }));
const events = vi.hoisted(() => new Map<string, () => void>());
vi.mock('../api', () => ({
  isTauri: false,
  // Every other call answers nothing: the list only needs `listMeetings`.
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onEvent: (name: string, cb: () => void) => {
    events.set(name, cb);
    return () => events.delete(name);
  },
  onResync: () => () => {},
}));
// The fake backend, seeded with made-up meetings: one every six hours, all older than its own two
// weekly meetings (13 and 20 days ago), so the oldest meeting is the last one seeded.
vi.mock('../mock-data', async (importOriginal) => {
  const original = await importOriginal<typeof import('../mock-data')>();
  const base = Date.now() - 30 * 86_400_000;
  const store = (i: number): MeetingStore => {
    const start = new Date(base - i * 6 * 3_600_000);
    return {
      meeting: {
        id: `synthetic-${i + 1}`, title: `Synthetic meeting ${i + 1}`, title_source: 'user',
        started_at: start.toISOString(), ended_at: new Date(start.getTime() + 1_800_000).toISOString(),
        status: 'done', confidential: false, agent_provider: null, correlation: 'off', call_app: null,
      },
      segments: [], speakers: [], notes: [], requests: [], reports: [], refs: [], decisions: [], actions: [], drafts: [],
    };
  };
  return { ...original, seedMeetings: () => Array.from({ length: SEEDED }, (_, i) => store(i)) };
});

let backend: Backend;
const fromBackend = (filter: MeetingFilter) => backend.invoke<MeetingSummary[]>('list_meetings', { filter });

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

/** Lets the pending promises settle (the fake backend answers after 25 to 65 ms), then updates the DOM. */
async function settle(ms = 100) {
  await new Promise((r) => setTimeout(r, ms));
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const titles = () => [...target.querySelectorAll('.mlist a.mitem .title')].map((e) => e.textContent?.trim());
const more = () =>
  [...target.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent?.trim() === 'Show older meetings');

async function show() {
  component = mount(Meetings, { target });
  flushSync();
  await settle();
}

async function type(text: string) {
  const box = target.querySelector<HTMLInputElement>('input[data-search]')!;
  box.value = text;
  box.dispatchEvent(new Event('input', { bubbles: true }));
  await settle(350);
}

beforeEach(() => {
  setLang('en');
  target = document.createElement('div');
  document.body.appendChild(target);
  location.hash = '#/meetings';
  router.route = { path: '/meetings', parts: ['meetings'], query: {} };
  backend = createMockBackend();
  events.clear();
  mocks.listMeetings.mockReset();
  mocks.listMeetings.mockImplementation(fromBackend);
});

afterEach(() => {
  if (component) unmount(component);
  component = null;
  target.remove();
  setLang('fr');
});

describe('Meetings list paging', () => {
  it('loads 100 meetings at a time and reaches the oldest one with the button', async () => {
    await show();
    expect(titles()).toHaveLength(100);

    more()!.click();
    await settle();
    expect(titles()).toHaveLength(200);
    expect(mocks.listMeetings).toHaveBeenLastCalledWith(expect.objectContaining({ limit: 100, offset: 100 }));

    more()!.click();
    await settle();
    expect(titles()).toHaveLength(COUNT);
    expect(titles().at(-1)).toBe(`Synthetic meeting ${SEEDED}`);
    expect(new Set(titles()).size).toBe(COUNT);
    // The last page was not full: there is nothing older.
    expect(more()).toBeUndefined();
  });

  it('starts again from the first page when the query changes', async () => {
    await show();
    more()!.click();
    await settle();
    expect(titles()).toHaveLength(200);

    await type('Synthetic');
    expect(titles()).toHaveLength(100);
    expect(mocks.listMeetings).toHaveBeenLastCalledWith(expect.objectContaining({ query: 'Synthetic', limit: 100 }));
    expect(mocks.listMeetings.mock.lastCall?.[0].offset ?? 0).toBe(0);
    expect(more()).toBeDefined();
  });

  it('keeps as many meetings as were shown when the meetings change', async () => {
    await show();
    more()!.click();
    await settle();
    expect(titles()).toHaveLength(200);

    events.get('steno://meetings')!();
    await settle();
    expect(titles()).toHaveLength(200);
    expect(more()).toBeDefined();
  });

  it('drops the older page that answers after the query changed', async () => {
    await show();
    let answer: (() => void) | undefined;
    mocks.listMeetings.mockImplementation((f: MeetingFilter) =>
      f.offset ? new Promise((r) => (answer = () => r(fromBackend(f)))) : fromBackend(f),
    );
    more()!.click();
    await settle();
    expect(answer).toBeDefined();

    await type('Synthetic meeting 7');
    const searched = titles();
    expect(searched.every((x) => x?.startsWith('Synthetic meeting 7'))).toBe(true);

    answer!();
    await settle();
    expect(titles()).toEqual(searched);
  });
});
