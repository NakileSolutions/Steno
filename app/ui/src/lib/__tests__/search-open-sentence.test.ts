import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting, MeetingDetail, SearchHit, Segment } from '../types';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import Search from '../../routes/Search.svelte';
import TranscriptTab from '../../routes/meeting/TranscriptTab.svelte';

const mocks = vi.hoisted(() => ({ search: vi.fn(), getTranscript: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  // Every other call answers nothing: these screens only need `search` and `getTranscript`.
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onResync: () => () => {},
  onEvent: () => () => {},
}));

const meeting: Meeting = {
  id: 'synthetic-meeting', title: 'Revue Nova', title_source: 'user',
  started_at: '2026-11-24T10:00:00+01:00', ended_at: '2026-11-24T11:30:00+01:00', status: 'done', confidential: false,
  agent_provider: null, correlation: 'off', call_app: null, project_id: null,
};
const detail: MeetingDetail = { meeting, speakers: [], requests: [], report: null, report_versions: [], refs: [],
  notes: [], actions: [], decisions: [], drafts: [] };

/** A 90-minute meeting: hundreds of sentences, the one searched for near the end. */
const transcript: Segment[] = Array.from({ length: 400 }, (_, i) => ({
  id: 1000 + i, meeting_id: meeting.id, seq: i + 1, ts: meeting.started_at, t0: i * 13, t1: i * 13 + 4,
  channel: i % 2 ? 'me' : 'them', speaker: i % 2 ? 'Moi' : 'Eux',
  text: i === 371 ? 'On garde la date du douze mars pour la bascule' : `Phrase synthétique numéro ${i}`,
  private: false, is_echo: false, request_id: null,
}));

let components: ReturnType<typeof mount>[] = [];
let target: HTMLElement;
let scrolled: { el: Element; opts: ScrollIntoViewOptions | boolean | undefined }[] = [];
let reducedMotion = false;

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
  scrolled = [];
  reducedMotion = false;
  vi.stubGlobal('matchMedia', (q: string) => ({
    matches: q.includes('reduce') && reducedMotion, addEventListener: () => {}, removeEventListener: () => {},
  }));
  Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', {
    value(this: Element, opts?: ScrollIntoViewOptions | boolean) {
      scrolled.push({ el: this, opts });
    },
    configurable: true,
  });
  mocks.search.mockReset();
  mocks.getTranscript.mockReset();
  projects.list = [];
  projects.loaded = true;
});

afterEach(async () => {
  for (const c of components) await unmount(c);
  components = [];
  target.remove();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollIntoView');
});

describe('a Search result', () => {
  it('links a sentence to its place in the transcript, a report excerpt to the report', async () => {
    location.hash = '#/search?q=douze%20mars';
    router.route = { path: '/search', parts: ['search'], query: { q: 'douze mars' } };
    const hit = (kind: 'segment' | 'report', segment_id: number | null): SearchHit => ({
      meeting_id: meeting.id, title: meeting.title, started_at: meeting.started_at, kind,
      snippet: 'la date du douze mars', ts: kind === 'segment' ? '2026-11-24T11:20:00+01:00' : null, segment_id,
    });
    mocks.search.mockResolvedValue([hit('segment', 1371), hit('report', null)]);
    components.push(mount(Search, { target }));
    await settle();

    const links = [...target.querySelectorAll<HTMLAnchorElement>('a.hit')].map((a) => a.getAttribute('href'));
    expect(links).toEqual([
      `#/meetings/${meeting.id}?tab=transcript&segment=1371`,
      `#/meetings/${meeting.id}?tab=report`,
    ]);
  });
});

describe('the transcript opened at a sentence', () => {
  /** The transcript answers after the tab is shown, as it does from the core. */
  async function open(focusId: string | undefined) {
    let answer: (s: Segment[]) => void = () => {};
    mocks.getTranscript.mockImplementation(() => new Promise<Segment[]>((r) => (answer = r)));
    components.push(mount(TranscriptTab, { target, props: { detail, focusId } }));
    await settle();
    expect(scrolled).toEqual([]);
    answer(transcript);
    await settle();
  }
  const row = (id: number) => target.querySelector<HTMLElement>(`[data-segment="${id}"]`);

  it('scrolls to that sentence once loaded, highlights it and moves focus to it', async () => {
    await open('1371');
    const el = row(1371)!;
    expect(el.textContent).toContain('douze mars');
    expect(scrolled.map((s) => s.el)).toEqual([el]);
    expect(scrolled[0].opts).toMatchObject({ block: 'center', behavior: 'smooth' });
    expect(el.classList.contains('flash')).toBe(true);
    expect(document.activeElement).toBe(el);
  });

  it('jumps without animation when the system asks for reduced motion', async () => {
    reducedMotion = true;
    await open('1371');
    expect(scrolled[0].opts).toMatchObject({ behavior: 'auto' });
  });

  it('stays at the top without a sentence to open, or with one no longer there', async () => {
    await open(undefined);
    await open('999999');
    expect(scrolled).toEqual([]);
    expect(target.querySelector('.flash')).toBeNull();
  });
});
