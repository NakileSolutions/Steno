import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting, Segment } from '../types';
import { live } from '../live.svelte';
import { capabilities } from '../capabilities.svelte';
import Island from '../../routes/Island.svelte';

const bus = vi.hoisted(() => ({ handlers: new Map<string, (payload: unknown) => void>() }));
const mocks = vi.hoisted(() => ({ getTranscript: vi.fn(), stopMeeting: vi.fn(), ask: vi.fn(), openMain: vi.fn(), addNote: vi.fn(), markMoment: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: true,
  openMain: (...args: unknown[]) => mocks.openMain(...args),
  api: {
    getTranscript: (...args: unknown[]) => mocks.getTranscript(...args),
    stopMeeting: () => mocks.stopMeeting(),
    ask: (...args: unknown[]) => mocks.ask(...args),
    addNote: (...args: unknown[]) => mocks.addNote(...args),
    markMoment: (...args: unknown[]) => mocks.markMoment(...args),
  },
  onEvent: (name: string, handler: (payload: unknown) => void) => {
    bus.handlers.set(name, handler);
    return () => bus.handlers.delete(name);
  },
}));

const meeting: Meeting = {
  id: 'synthetic-meeting', title: 'Synthetic meeting', title_source: 'user',
  started_at: '2026-01-01T00:00:00Z', ended_at: null, status: 'live', confidential: false,
  agent_provider: null, correlation: 'off', call_app: null, project_id: null,
};
const seg = (id: number, text: string, extra: Partial<Segment> = {}): Segment => ({
  id, meeting_id: meeting.id, seq: id, ts: meeting.started_at, t0: id * 3, t1: id * 3 + 2,
  channel: 'them', speaker: 'Eux', text, private: false, is_echo: false, request_id: null, ...extra,
});

let component: ReturnType<typeof mount> | undefined;
let target: HTMLElement;

async function render(state: Partial<typeof live.s> = {}) {
  live.s = { ...live.s, meeting, state: 'listening', aside: false, ...state };
  target = document.createElement('div');
  document.body.appendChild(target);
  component = mount(Island, { target });
  flushSync();
  await tick();
  await tick();
}

async function emit(name: string, payload: unknown) {
  bus.handlers.get(name)?.(payload);
  flushSync();
  await tick();
}

beforeEach(() => {
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
  vi.stubGlobal('requestAnimationFrame', () => 0);
  vi.stubGlobal('cancelAnimationFrame', () => {});
  mocks.getTranscript.mockReset().mockResolvedValue([seg(1, 'Synthetic first sentence'), seg(2, 'Synthetic second sentence')]);
  mocks.stopMeeting.mockReset().mockResolvedValue(null);
  mocks.ask.mockReset();
  mocks.openMain.mockReset().mockResolvedValue(undefined);
  capabilities.local_only = false;
});
afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target?.remove();
  bus.handlers.clear();
  live.s = { ...live.s, meeting: null, state: 'idle', aside: false };
  vi.unstubAllGlobals();
});

describe('island', () => {
  it('shows only the state while collapsed, the last three public sentences on hover', async () => {
    await render();
    expect(target.textContent).not.toContain('Synthetic first sentence');
    expect(mocks.getTranscript).toHaveBeenCalledWith(meeting.id, false);

    await emit('steno://island', { expanded: true });
    expect(target.textContent).toContain('Synthetic second sentence');
    await emit('steno://segment', seg(3, 'Synthetic third sentence'));
    await emit('steno://segment', seg(4, 'Synthetic aside sentence', { private: true }));
    await emit('steno://segment', seg(5, 'Synthetic fourth sentence'));
    const text = target.textContent ?? '';
    expect(text).not.toContain('Synthetic first sentence');
    expect(text).not.toContain('Synthetic aside sentence');
    expect(text).toContain('Synthetic fourth sentence');
    // An echo found later leaves the list, and an earlier sentence takes its place.
    await emit('steno://segment', seg(5, 'Synthetic fourth sentence', { is_echo: true }));
    expect(target.textContent).not.toContain('Synthetic fourth sentence');
    expect(target.textContent).toContain('Synthetic first sentence');

    await emit('steno://island', { expanded: false });
    expect(target.textContent).not.toContain('Synthetic second sentence');
  });

  it('opens the live transcript in the main window when the sentences are clicked', async () => {
    await render();
    await emit('steno://island', { expanded: true });
    const open = target.querySelector<HTMLButtonElement>('button.open')!;
    expect(open.textContent).toContain('Synthetic second sentence');
    open.click();
    expect(mocks.openMain).toHaveBeenCalledWith('/live');
    // Stop does not open the app.
    target.querySelector<HTMLButtonElement>('button.stop')!.click();
    expect(mocks.openMain).toHaveBeenCalledTimes(1);
  });

  it('folds back instead of vanishing when the cursor leaves, unless the system asks for less motion', async () => {
    vi.stubGlobal('matchMedia', () => ({ matches: false, addEventListener: () => {}, removeEventListener: () => {} }));
    // jsdom has no Web Animations: an animation that never ends, so the folding state can be seen.
    const animate = vi.fn(() => ({ cancel: () => {}, finish: () => {}, onfinish: null, currentTime: 0, finished: new Promise(() => {}) }));
    Object.defineProperty(Element.prototype, 'animate', { value: animate, configurable: true, writable: true });
    try {
      await render();
      await emit('steno://island', { expanded: true });
      expect(target.querySelector('.more')).not.toBeNull();
      animate.mockClear();
      await emit('steno://island', { expanded: false });
      // Still there while it folds back, animated, not removed at once.
      expect(target.querySelector('.more')).not.toBeNull();
      expect(animate).toHaveBeenCalled();
    } finally {
      delete (Element.prototype as { animate?: unknown }).animate;
    }
  });

  it('merges with the camera notch: the time and the waveform on either side of it', async () => {
    await render();
    const island = target.querySelector<HTMLElement>('.island')!;
    expect(island.classList.contains('notched')).toBe(false);
    expect(target.querySelector('.camera')).toBeNull();

    await emit('steno://island', { expanded: false, notch: { width: 185, height: 32 } });
    expect(island.classList.contains('notched')).toBe(true);
    expect(island.style.getPropertyValue('--notch-w')).toBe('185px');
    expect(island.style.getPropertyValue('--notch-h')).toBe('32px');
    // Nothing is drawn under the camera: the dot and waveform on the left, the time on the right.
    const bar = target.querySelector('.bar')!;
    expect([...bar.children].map((c) => c.className.split(' ').filter((n) => !n.startsWith('svelte-')).join(' '))).toEqual([
      'ear left',
      'camera',
      'ear right',
    ]);

    // A screen without a notch: back to the pill below the menu bar.
    await emit('steno://island', { expanded: false, notch: null });
    expect(island.classList.contains('notched')).toBe(false);
  });

  it('shows no text during an aside or for a confidential meeting', async () => {
    await render({ aside: true });
    await emit('steno://island', { expanded: true });
    expect(target.textContent).not.toContain('Synthetic second sentence');
    expect(target.textContent).toContain('Aparté');
    await unmount(component!);
    component = undefined;
    target.remove();

    await render({ meeting: { ...meeting, confidential: true } });
    await emit('steno://island', { expanded: true });
    expect(target.textContent).not.toContain('Synthetic second sentence');
    expect(target.textContent).toContain('Réunion confidentielle');
    // No question for a confidential meeting: it makes no AI call.
    expect(target.querySelector('form.ask')).toBeNull();
  });

  it('stops listening and asks about the live meeting, unless the AI is local only', async () => {
    mocks.ask.mockResolvedValue({ id: 'r1', status: 'running', summary: null, answer_md: null, error: null });
    await render();
    await emit('steno://island', { expanded: true });

    target.querySelector<HTMLButtonElement>('button.stop')!.click();
    expect(mocks.stopMeeting).toHaveBeenCalledTimes(1);

    const input = target.querySelector<HTMLInputElement>('form.ask input')!;
    input.value = 'What did we decide?';
    input.dispatchEvent(new Event('input'));
    target.querySelector<HTMLFormElement>('form.ask')!.requestSubmit();
    await tick();
    expect(mocks.ask).toHaveBeenCalledWith('What did we decide?', meeting.id);
    await tick();
    expect(target.textContent).toContain('Sténo cherche…');
    await emit('steno://request', { id: 'r1', status: 'done', summary: 'Synthetic answer', answer_md: null, error: null });
    expect(target.textContent).toContain('Synthetic answer');

    capabilities.local_only = true;
    flushSync();
    expect(target.querySelector('form.ask')).toBeNull();
    expect(target.querySelector('button.stop')).not.toBeNull();
  });

  it('adds a line to the meeting notes and marks the moment, even for a confidential meeting (#944)', async () => {
    mocks.addNote.mockReset().mockResolvedValue({ id: 1 });
    mocks.markMoment.mockReset().mockResolvedValue({ id: 2, private: true });
    await render({ meeting: { ...meeting, confidential: true } });
    await emit('steno://island', { expanded: true });
    const input = target.querySelector<HTMLInputElement>('form.quick input')!;
    input.value = 'Synthetic note';
    input.dispatchEvent(new Event('input'));
    target.querySelector<HTMLFormElement>('form.quick')!.requestSubmit();
    await tick();
    expect(mocks.addNote).toHaveBeenCalledWith(meeting.id, 'Synthetic note');
    await tick();
    expect(target.textContent).toContain('Ajouté aux notes de la réunion.');
    target.querySelector<HTMLButtonElement>('button.mark')!.click();
    await tick();
    await tick();
    expect(mocks.markMoment).toHaveBeenCalledTimes(1);
    expect(target.textContent).toContain('Moment marqué dans les notes. (aparté : hors du compte rendu)');
  });
});
