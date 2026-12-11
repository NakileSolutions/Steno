import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { Meeting, MeetingDetail, Segment } from '../types';
import TranscriptTab from '../../routes/meeting/TranscriptTab.svelte';

// Transcript requests, answered by the test in the order it chooses.
const requests = vi.hoisted(() => [] as { includePrivate: boolean; resolve: (list: Segment[]) => void }[]);
vi.mock('../api', () => ({
  api: {
    getTranscript: (_id: string, includePrivate: boolean) =>
      new Promise<Segment[]>((resolve) => requests.push({ includePrivate, resolve })),
    getMeeting: async () => ({ speakers: [], requests: [] }),
    listExtracts: async () => [],
    listProjects: async () => [],
    suggestProject: async () => null,
  },
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const meeting: Meeting = {
  id: 'synthetic-meeting', title: 'Synthetic meeting', title_source: 'user',
  started_at: '2026-01-01T00:00:00Z', ended_at: null, status: 'done', confidential: false,
  agent_provider: null, correlation: 'off', call_app: null, project_id: null,
};
function sentence(id: number, text: string, isPrivate: boolean): Segment {
  return {
    id, meeting_id: meeting.id, seq: id, ts: meeting.started_at, t0: id * 10, t1: id * 10 + 2,
    channel: 'me', speaker: 'Moi', text, private: isPrivate, is_echo: false, request_id: null,
  };
}
const shared = sentence(1, 'Synthetic shared sentence', false);
const aside = sentence(2, 'Synthetic aside sentence', true);

let component: ReturnType<typeof mount> | undefined;
let target: HTMLElement | undefined;
beforeEach(() => {
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
  vi.stubGlobal('requestAnimationFrame', () => 0);
  vi.stubGlobal('cancelAnimationFrame', () => {});
  Object.defineProperty(HTMLElement.prototype, 'scrollTo', { value: () => {}, configurable: true });
});
afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target?.remove();
  target = undefined;
  requests.length = 0;
  vi.unstubAllGlobals();
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollTo');
});

const settle = () => new Promise((r) => setTimeout(r, 0));

it('keeps the asides when the reply to the first request arrives after the switch was turned on', async () => {
  target = document.createElement('div');
  document.body.appendChild(target);
  const detail: MeetingDetail = { meeting, speakers: [], requests: [], report: null, report_versions: [], refs: [],
    notes: [], actions: [], decisions: [], drafts: [] };
  component = mount(TranscriptTab, { target, props: { detail } });
  flushSync();
  await tick();

  // The first request, asides hidden, is still on its way.
  expect(requests).toHaveLength(1);
  expect(requests[0]!.includePrivate).toBe(false);
  target.querySelector<HTMLInputElement>('input[role="switch"]')!.click();
  flushSync();
  await tick();
  expect(requests).toHaveLength(2);
  expect(requests[1]!.includePrivate).toBe(true);

  requests[1]!.resolve([shared, aside]);
  await settle();
  flushSync();
  expect(target.textContent).toContain(aside.text);

  // The older reply comes last: it must not put the asides back out of the list.
  requests[0]!.resolve([shared]);
  await settle();
  flushSync();
  expect(target.textContent).toContain(aside.text);
});
