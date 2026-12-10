import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting, MeetingDetail, Segment } from '../types';
import { live } from '../live.svelte';
import { toasts } from '../ui.svelte';
import Live from '../../routes/Live.svelte';
import TranscriptTab from '../../routes/meeting/TranscriptTab.svelte';
import Toasts from '../components/Toasts.svelte';

const meeting: Meeting = {
  id: 'synthetic-meeting', title: 'Synthetic meeting', title_source: 'user',
  started_at: '2026-01-01T00:00:00Z', ended_at: null, status: 'live', confidential: false,
  agent_provider: null, correlation: 'off', call_app: null, project_id: null,
};
const segment: Segment = {
  id: 7, meeting_id: meeting.id, seq: 1, ts: meeting.started_at, t0: 20, t1: 22,
  channel: 'me', speaker: 'Moi', text: 'Synthetic sentence never said', private: false,
  is_echo: false, request_id: null,
};

const backend = vi.hoisted(() => ({
  deleteSegment: (_id: number): Promise<null> => Promise.resolve(null),
  getTranscript: (_id: string, _private: boolean): Promise<Segment[]> => Promise.resolve([]),
}));
vi.mock('../api', () => ({
  api: {
    getTranscript: (id: string, p: boolean) => backend.getTranscript(id, p),
    getMeeting: async () => ({ speakers: [], requests: [] }),
    listProjects: async () => [],
    suggestProject: async () => null,
    deleteSegment: (id: number) => backend.deleteSegment(id),
    listExtracts: async () => [],
  },
  onEvent: () => () => {},
  onResync: () => () => {},
}));

let component: ReturnType<typeof mount> | undefined;
let target: HTMLElement;
let deleteSegment: ReturnType<typeof vi.fn<(id: number) => Promise<null>>>;

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
  vi.stubGlobal('requestAnimationFrame', () => 0);
  vi.stubGlobal('cancelAnimationFrame', () => {});
  Object.defineProperty(HTMLElement.prototype, 'scrollTo', { value: () => {}, configurable: true });
  deleteSegment = vi.fn(async () => null);
  backend.deleteSegment = deleteSegment;
  backend.getTranscript = async () => [{ ...segment }];
});
afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target?.remove();
  toasts.list = [];
  live.s = { ...live.s, meeting: null, state: 'idle' };
  vi.useRealTimers();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollTo');
});

async function settle() {
  flushSync();
  for (let i = 0; i < 4; i++) await tick();
}

async function open(view: 'live' | 'transcript') {
  target = document.createElement('div');
  document.body.appendChild(target);
  live.s = { ...live.s, meeting, state: 'listening' };
  if (view === 'live') {
    component = mount(Live, { target });
  } else {
    const detail: MeetingDetail = { meeting, speakers: [], requests: [], report: null, report_versions: [], refs: [],
      notes: [], actions: [], decisions: [], drafts: [] };
    component = mount(TranscriptTab, { target, props: { detail } });
  }
  await settle();
  expect(target.textContent).toContain(segment.text);
}

async function clickTrash() {
  target.querySelector<HTMLButtonElement>('button.del')!.click();
  await settle();
}

describe('deleting a transcript sentence', () => {
  for (const view of ['live', 'transcript'] as const) {
    it(`${view}: Undo in the toast restores the sentence and never deletes it`, async () => {
      await open(view);
      await clickTrash();
      expect(target.textContent).not.toContain(segment.text);
      expect(toasts.list).toHaveLength(1);
      expect(toasts.list[0].text).toBe('Phrase supprimée.');
      const bar = document.createElement('div');
      document.body.appendChild(bar);
      const shown = mount(Toasts, { target: bar });
      flushSync();
      const undo = [...bar.querySelectorAll('button')].find((b) => b.textContent === 'Annuler la suppression');
      undo!.click();
      await settle();
      await unmount(shown);
      bar.remove();
      expect(target.textContent).toContain(segment.text);
      expect(toasts.list).toHaveLength(0);
      await vi.advanceTimersByTimeAsync(10_000);
      expect(deleteSegment).not.toHaveBeenCalled();
      expect(target.textContent).toContain(segment.text);
    });

    it(`${view}: without Undo, the sentence is deleted once after the delay`, async () => {
      await open(view);
      await clickTrash();
      await vi.advanceTimersByTimeAsync(5_000);
      expect(deleteSegment).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(1_500);
      expect(deleteSegment).toHaveBeenCalledTimes(1);
      expect(deleteSegment).toHaveBeenCalledWith(segment.id);
      expect(toasts.list).toHaveLength(0);
      await vi.advanceTimersByTimeAsync(10_000);
      expect(deleteSegment).toHaveBeenCalledTimes(1);
      await settle();
      expect(target.textContent).not.toContain(segment.text);
    });

    it(`${view}: the deletion waits while the Undo toast is hovered`, async () => {
      await open(view);
      await clickTrash();
      const bar = document.createElement('div');
      document.body.appendChild(bar);
      const shown = mount(Toasts, { target: bar });
      flushSync();
      const el = bar.querySelector<HTMLElement>('.toast')!;
      el.dispatchEvent(new Event('pointerenter'));
      await vi.advanceTimersByTimeAsync(30_000);
      expect(deleteSegment).not.toHaveBeenCalled();
      expect(toasts.list).toHaveLength(1);
      el.dispatchEvent(new Event('pointerleave'));
      await vi.advanceTimersByTimeAsync(6_500);
      expect(deleteSegment).toHaveBeenCalledTimes(1);
      expect(toasts.list).toHaveLength(0);
      await unmount(shown);
      bar.remove();
    });

    it(`${view}: closing the Undo toast deletes the sentence at once`, async () => {
      await open(view);
      await clickTrash();
      const bar = document.createElement('div');
      document.body.appendChild(bar);
      const shown = mount(Toasts, { target: bar });
      flushSync();
      bar.querySelector<HTMLButtonElement>('button[aria-label="Fermer le message"]')!.click();
      await settle();
      expect(deleteSegment).toHaveBeenCalledTimes(1);
      await vi.advanceTimersByTimeAsync(10_000);
      expect(deleteSegment).toHaveBeenCalledTimes(1);
      await unmount(shown);
      bar.remove();
    });

    it(`${view}: leaving the screen deletes the pending sentence at once`, async () => {
      await open(view);
      await clickTrash();
      await unmount(component!);
      component = undefined;
      expect(deleteSegment).toHaveBeenCalledTimes(1);
      expect(deleteSegment).toHaveBeenCalledWith(segment.id);
      expect(toasts.list).toHaveLength(0);
      await vi.advanceTimersByTimeAsync(10_000);
      expect(deleteSegment).toHaveBeenCalledTimes(1);
    });

    it(`${view}: a failed deletion brings the sentence back`, async () => {
      deleteSegment.mockRejectedValueOnce(new Error('Synthetic failure'));
      await open(view);
      await clickTrash();
      await vi.advanceTimersByTimeAsync(6_500);
      await settle();
      expect(target.textContent).toContain(segment.text);
      expect(toasts.list.map((x) => x.text)).toContain('Synthetic failure');
    });
  }

  it('transcript: a reload during the delay keeps the sentence hidden', async () => {
    await open('transcript');
    await clickTrash();
    // Showing private sentences reloads the transcript, which still holds the pending one.
    target.querySelector<HTMLInputElement>('input.switch')!.click();
    await settle();
    expect(target.textContent).not.toContain(segment.text);
    await vi.advanceTimersByTimeAsync(6_500);
    expect(deleteSegment).toHaveBeenCalledTimes(1);
    await settle();
    expect(target.textContent).not.toContain(segment.text);
  });
});
