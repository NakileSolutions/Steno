import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Note } from '../types';
import { notesMarkdown } from '../report';
import LiveNotepad from '../components/LiveNotepad.svelte';

// The notepad of the Live screen (#944): saved while typing, keyboard only, "mark this moment".

const mocks = vi.hoisted(() => ({
  addNote: vi.fn(),
  updateNote: vi.fn(),
  deleteNote: vi.fn(),
  markMoment: vi.fn(),
  getMeeting: vi.fn(),
  handlers: {} as Record<string, ((p: unknown) => void)[]>,
}));
vi.mock('../api', () => ({
  isTauri: false,
  api: new Proxy({}, { get: (_, k: string) => (k in mocks && k !== 'handlers' ? mocks[k as 'addNote'] : async () => null) }),
  onEvent: (name: string, fn: (p: unknown) => void) => {
    (mocks.handlers[name] ??= []).push(fn);
    return () => {
      mocks.handlers[name] = mocks.handlers[name].filter((f) => f !== fn);
    };
  },
}));

const ID = 'm-944';
let stored: Note[] = [];
let next = 10;
const note = (id: number, text: string, extra: Partial<Note> = {}): Note => ({
  id, meeting_id: ID, ts: '2026-11-24T10:05:00+01:00', text, source: 'user', at_s: 300, kind: 'text', private: false, ...extra,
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

const lines = () => [...target.querySelectorAll<HTMLTextAreaElement>('textarea[data-line]')];
const draft = () => target.querySelector<HTMLTextAreaElement>('textarea.draft')!;

function typeIn(el: HTMLTextAreaElement, text: string) {
  el.focus();
  el.value = text;
  el.dispatchEvent(new Event('input', { bubbles: true }));
  flushSync();
}

function press(el: Element, key: string, opts: KeyboardEventInit = {}) {
  el.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...opts }));
  flushSync();
}

beforeEach(async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  target = document.createElement('div');
  document.body.appendChild(target);
  mocks.handlers = {};
  next = 10;
  stored = [note(1, '# Budget'), note(2, '- revoir le devis'), note(3, 'Jade part en janvier', { private: true })];
  mocks.addNote.mockReset().mockImplementation(async (_: string, text: string) => {
    const n = note(next++, text);
    stored.push(n);
    return { ...n };
  });
  mocks.updateNote.mockReset().mockImplementation(async (id: number, text: string) => {
    const n = stored.find((x) => x.id === id);
    if (n) n.text = text;
    return null;
  });
  mocks.deleteNote.mockReset().mockImplementation(async (id: number) => {
    stored = stored.filter((x) => x.id !== id);
    return null;
  });
  mocks.markMoment.mockReset().mockImplementation(async () => {
    const n = note(next++, '', { kind: 'mark', at_s: 420 });
    stored.push(n);
    return { ...n };
  });
  mocks.getMeeting.mockReset().mockImplementation(async () => ({ notes: stored.map((n) => ({ ...n })) }));
  component = mount(LiveNotepad, { target, props: { meetingId: ID, loaded: stored.map((n) => ({ ...n })) } });
  await settle();
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
  vi.useRealTimers();
});

describe('live notepad', () => {
  it('shows the outline and marks the notes of an aside', () => {
    expect(lines().map((l) => l.value)).toEqual(['# Budget', '- revoir le devis', 'Jade part en janvier']);
    const items = [...target.querySelectorAll('ol.lines li')];
    expect(items[0].classList.contains('heading')).toBe(true);
    expect(items[1].classList.contains('item')).toBe(true);
    expect(items[2].classList.contains('private')).toBe(true);
  });

  it('saves the new line from its first character, then while typing, and Enter starts another one', async () => {
    typeIn(draft(), 'A');
    await settle();
    expect(mocks.addNote).toHaveBeenCalledWith(ID, 'A');
    typeIn(draft(), 'Appeler Malo');
    await vi.advanceTimersByTimeAsync(450);
    await settle();
    expect(mocks.updateNote).toHaveBeenCalledWith(10, 'Appeler Malo');
    expect(stored.find((n) => n.id === 10)?.text).toBe('Appeler Malo');
    // Still the line being typed: not listed twice.
    expect(lines()).toHaveLength(3);
    press(draft(), 'Enter');
    await settle();
    expect(draft().value).toBe('');
    expect(lines().map((l) => l.value)).toContain('Appeler Malo');
    expect(mocks.addNote).toHaveBeenCalledTimes(1);
  });

  it('a line emptied while being typed is removed', async () => {
    typeIn(draft(), 'x');
    await settle();
    typeIn(draft(), '');
    await settle();
    expect(mocks.deleteNote).toHaveBeenCalledWith(10);
  });

  it('edits a line and saves it without leaving the field; Backspace on an empty line removes it', async () => {
    typeIn(lines()[1], '- revoir le devis avec Malo');
    await vi.advanceTimersByTimeAsync(450);
    await settle();
    expect(mocks.updateNote).toHaveBeenCalledWith(2, '- revoir le devis avec Malo');
    typeIn(lines()[1], '');
    press(lines()[1], 'Backspace');
    await settle();
    expect(mocks.deleteNote).toHaveBeenCalledWith(2);
    expect(lines().map((l) => l.value)).toEqual(['# Budget', 'Jade part en janvier']);
    expect(document.activeElement).toBe(lines()[0]);
  });

  it('moves between lines with the arrows, and Enter goes to the new line', () => {
    const [first, second] = lines();
    second.focus();
    second.setSelectionRange(0, 0);
    press(second, 'ArrowUp');
    expect(document.activeElement).toBe(first);
    press(first, 'Enter');
    expect(document.activeElement).toBe(draft());
  });

  it('marks the moment with the button or the keyboard shortcut', async () => {
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'M', metaKey: true, shiftKey: true, bubbles: true, cancelable: true }));
    await settle();
    expect(mocks.markMoment).toHaveBeenCalledWith(ID);
    const marked = [...target.querySelectorAll('ol.lines li.mark')];
    expect(marked).toHaveLength(1);
    target.querySelector<HTMLButtonElement>('.markbtn')!.click();
    await settle();
    expect(mocks.markMoment).toHaveBeenCalledTimes(2);
  });

  it('reads the notes again when one is added elsewhere', async () => {
    stored.push(note(50, 'Dictée : prévenir le support', { source: 'voice' }));
    for (const fn of mocks.handlers['steno://notes'] ?? []) fn({ meeting_id: ID });
    await settle();
    expect(lines().map((l) => l.value)).toContain('Dictée : prévenir le support');
    for (const fn of mocks.handlers['steno://notes'] ?? []) fn({ meeting_id: 'another' });
    await settle();
    // Once when shown, once for its meeting's event.
    expect(mocks.getMeeting).toHaveBeenCalledTimes(2);
  });
});

describe('notes in the printed summary', () => {
  it('keeps the outline, the times and the marked moments, never the notes of an aside', () => {
    const md = notesMarkdown(
      [
        note(1, '# Budget', { at_s: 60 }),
        note(2, '- revoir le devis', { at_s: 65 }),
        note(3, 'Relancer le prestataire', { at_s: null }),
        note(4, '', { kind: 'mark', at_s: 3725 }),
        note(5, 'Jade part en janvier', { private: true }),
      ],
      'Notes prises pendant la réunion',
      'Moment marqué',
    );
    expect(md).toBe(
      '\n\n## Notes prises pendant la réunion\n\n### Budget (01:00)\n- revoir le devis (01:05)\n- Relancer le prestataire\n- ⏱ (1:02:05) Moment marqué\n',
    );
    expect(notesMarkdown([note(5, 'x', { private: true })], 'Notes', 'Moment')).toBe('');
  });
});
