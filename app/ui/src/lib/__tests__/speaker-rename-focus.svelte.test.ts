import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting, MeetingDetail, Segment } from '../types';
import { live } from '../live.svelte';
import Live from '../../routes/Live.svelte';
import TranscriptTab from '../../routes/meeting/TranscriptTab.svelte';

const meeting: Meeting = {
  id: 'synthetic-meeting', title: 'Synthetic meeting', title_source: 'user',
  started_at: '2026-01-01T00:00:00Z', ended_at: null, status: 'live', confidential: false,
  agent_provider: null, correlation: 'off', call_app: null, project_id: null,
};
const segment: Segment = {
  id: 7, meeting_id: meeting.id, seq: 1, ts: meeting.started_at, t0: 20, t1: 22,
  channel: 'them', speaker: 'Eux-2', text: 'Synthetic sentence from a remote speaker', private: false,
  is_echo: false, request_id: null,
};

const renameSpeaker = vi.hoisted(() => ({ fn: (_id: string, _label: string, _name: string): Promise<null> => Promise.resolve(null) }));
vi.mock('../api', () => ({
  api: {
    getTranscript: async () => [{ ...segment }],
    getMeeting: async () => ({ speakers: [], requests: [] }),
    listProjects: async () => [],
    suggestProject: async () => null,
    renameSpeaker: (id: string, label: string, name: string) => renameSpeaker.fn(id, label, name),
  },
  onEvent: () => () => {},
  onResync: () => () => {},
}));

let component: ReturnType<typeof mount> | undefined;
let target: HTMLElement;

beforeEach(() => {
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
  vi.stubGlobal('requestAnimationFrame', () => 0);
  vi.stubGlobal('cancelAnimationFrame', () => {});
  Object.defineProperty(HTMLElement.prototype, 'scrollTo', { value: () => {}, configurable: true });
  renameSpeaker.fn = async () => null;
});
afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target?.remove();
  live.s = { ...live.s, meeting: null, state: 'idle' };
  vi.unstubAllGlobals();
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollTo');
});

async function settle() {
  flushSync();
  for (let i = 0; i < 4; i++) await tick();
}

async function openTranscript() {
  target = document.createElement('div');
  document.body.appendChild(target);
  // Deeply reactive, as in MeetingDetail.svelte, so a rename shows in the chip.
  const detail: MeetingDetail = $state({ meeting, speakers: [], requests: [], report: null, report_versions: [], refs: [],
    notes: [], actions: [], decisions: [], drafts: [] });
  component = mount(TranscriptTab, { target, props: { detail } });
  await settle();
  expect(target.textContent).toContain(segment.text);
}

function toolbarChip(): HTMLButtonElement {
  const chip = target.querySelector<HTMLButtonElement>('.toolbar button.sp');
  expect(chip).not.toBeNull();
  return chip!;
}

async function startRename(): Promise<HTMLInputElement> {
  toolbarChip().click();
  await settle();
  const input = target.querySelector<HTMLInputElement>('.toolbar input.sp-input');
  expect(input).not.toBeNull();
  expect(document.activeElement).toBe(input);
  return input!;
}

function press(input: HTMLInputElement, key: string) {
  input.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
}

describe('inline speaker renaming in the transcript', () => {
  it('names the speaker buttons after the rename action', async () => {
    await openTranscript();
    expect(toolbarChip().getAttribute('aria-label')).toBe('Renommer Intervenant 2');
    expect(target.querySelector('.who button.sp')?.getAttribute('aria-label')).toBe('Renommer Intervenant 2');
  });

  it('puts focus back on the renamed speaker button after Enter', async () => {
    const calls: string[] = [];
    renameSpeaker.fn = async (_id, label, name) => {
      calls.push(`${label}=${name}`);
      return null;
    };
    await openTranscript();
    const input = await startRename();
    input.value = 'Karim';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    press(input, 'Enter');
    await settle();
    expect(calls).toEqual(['Eux-2=Karim']);
    const chip = toolbarChip();
    expect(chip.getAttribute('aria-label')).toBe('Renommer Karim');
    expect(document.activeElement).toBe(chip);
  });

  it('puts focus back on the speaker button after Escape, without renaming', async () => {
    const rename = vi.fn(async () => null);
    renameSpeaker.fn = rename;
    await openTranscript();
    const input = await startRename();
    input.value = 'Karim';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    press(input, 'Escape');
    await settle();
    expect(rename).not.toHaveBeenCalled();
    const chip = toolbarChip();
    expect(chip.getAttribute('aria-label')).toBe('Renommer Intervenant 2');
    expect(document.activeElement).toBe(chip);
  });

  it('leaves focus where the user moved it when the field loses focus', async () => {
    await openTranscript();
    const input = await startRename();
    const other = target.querySelector<HTMLInputElement>('input.switch')!;
    other.focus();
    await settle();
    expect(target.querySelector('.toolbar input.sp-input')).toBeNull();
    expect(document.activeElement).toBe(other);
    expect(input.isConnected).toBe(false);
  });
});

describe('speaker buttons on the live screen', () => {
  it('name the rename action', async () => {
    target = document.createElement('div');
    document.body.appendChild(target);
    live.s = { ...live.s, meeting, state: 'listening' };
    component = mount(Live, { target });
    await settle();
    expect(target.textContent).toContain(segment.text);
    const who = target.querySelector<HTMLButtonElement>('button.who.rename');
    expect(who?.getAttribute('aria-label')).toBe('Renommer Intervenant 2');
  });
});
