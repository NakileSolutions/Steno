import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting, MeetingDetail, Segment } from '../types';
import { live } from '../live.svelte';
import Live from '../../routes/Live.svelte';
import TranscriptTab from '../../routes/meeting/TranscriptTab.svelte';

const bus = vi.hoisted(() => ({
  handlers: new Map<string, (payload: Segment) => void>(),
  resync: new Set<() => void>(),
  transcript: [] as Segment[],
}));
vi.mock('../api', () => ({
  api: {
    getTranscript: async () => bus.transcript,
    getMeeting: async () => ({ speakers: [], requests: [] }),
    listProjects: async () => [],
    suggestProject: async () => null,
  },
  onEvent: (name: string, handler: (payload: Segment) => void) => {
    bus.handlers.set(name, handler);
    return () => bus.handlers.delete(name);
  },
  onResync: (cb: () => void) => {
    bus.resync.add(cb);
    return () => bus.resync.delete(cb);
  },
}));

const meeting: Meeting = {
  id: 'synthetic-meeting', title: 'Synthetic meeting', title_source: 'user',
  started_at: '2026-01-01T00:00:00Z', ended_at: null, status: 'live', confidential: false,
  agent_provider: null, correlation: 'off', call_app: null, project_id: null,
};
const segment: Segment = {
  id: 7, meeting_id: meeting.id, seq: 1, ts: meeting.started_at, t0: 20, t1: 22,
  channel: 'me', speaker: 'Moi', text: 'Synthetic microphone sentence', private: false,
  is_echo: false, request_id: null,
};

let component: ReturnType<typeof mount> | undefined;
let target: HTMLElement;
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
  bus.handlers.clear();
  bus.resync.clear();
  bus.transcript = [];
  live.s = { ...live.s, meeting: null, state: 'idle' };
  vi.unstubAllGlobals();
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollTo');
});

describe('segment updates', () => {
  async function mountView(view: 'live' | 'transcript') {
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
    flushSync();
    await tick();
    await tick();
  }

  for (const view of ['live', 'transcript'] as const) {
    it(`${view} puts a sentence that arrives late before the ones said after it`, async () => {
      bus.transcript = [segment];
      await mountView(view);
      await new Promise((r) => setTimeout(r, 0));
      bus.handlers.get('steno://segment')!({ ...segment, id: 8, t0: 10, text: 'Earlier synthetic sentence' });
      await tick();
      const text = target.textContent!;
      expect(text).toContain('Earlier synthetic sentence');
      expect(text.indexOf('Earlier synthetic sentence')).toBeLessThan(text.indexOf(segment.text));
    });

    it(`${view} reloads the transcript once the event stream reconnects`, async () => {
      await mountView(view);
      expect(bus.resync.size).toBe(1);
      expect(target.textContent).not.toContain(segment.text);
      // Sentence sent while the stream was down: only a reload shows it.
      bus.transcript = [segment];
      bus.resync.forEach((cb) => cb());
      await new Promise((r) => setTimeout(r, 0));
      await tick();
      expect(target.textContent?.split(segment.text)).toHaveLength(2);
    });

    it(`${view} replaces an existing ID and hides a retroactive echo without duplicates`, async () => {
      await mountView(view);
      const emit = async (s: Segment) => {
        bus.handlers.get('steno://segment')!(s);
        await tick();
      };
      await emit(segment);
      expect(target.textContent).toContain(segment.text);
      await emit({ ...segment, text: 'Updated synthetic sentence' });
      expect(target.textContent).not.toContain(segment.text);
      expect(target.textContent?.split('Updated synthetic sentence')).toHaveLength(2);
      await emit({ ...segment, text: 'Updated synthetic sentence', is_echo: true });
      expect(target.textContent).not.toContain('Updated synthetic sentence');
      // A second update must restore exactly one row, with no stale copy left behind.
      await emit(segment);
      expect(target.textContent?.split(segment.text)).toHaveLength(2);
    });
  }
});
