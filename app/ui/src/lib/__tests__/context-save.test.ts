import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { MeetingContext, ProjectDetail } from '../types';
import { router } from '../router.svelte';
import ContextEditor from '../components/ContextEditor.svelte';
import ProjectDetailView from '../../routes/ProjectDetail.svelte';

// Context typed in a meeting or a project is saved while typing (after a pause) and when the
// editor goes away, not only when the field loses focus: a keyboard shortcut or a route change
// can remove the field without a blur (#469).

const mocks = vi.hoisted(() => ({
  getMeetingContext: vi.fn(),
  setMeetingContext: vi.fn(),
  getProject: vi.fn(),
  updateProject: vi.fn(),
}));
vi.mock('../api', () => ({
  isTauri: false,
  openExternal: async () => {},
  fileBase64: async () => '',
  // Every other call answers an empty list: the editors only need the ones above.
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => []) }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

function context(extra: Partial<MeetingContext> = {}): MeetingContext {
  return { meeting_id: 'synthetic-nova', text: '', template: null, files: [], report_at: null, quota: null, in_progress: [], failure: null, ...extra };
}

function project(extra: Partial<ProjectDetail> = {}): ProjectDetail {
  return {
    id: 7, name: 'Synthetic Nova', context: '', template: null, archived: false, created_at: '2026-11-02T09:00:00+01:00',
    updated_at: null, language: null, files: [], doc_chars: 0, doc_limit: 100000, status: null, ...extra,
  };
}

/** Lets the pending API answers settle (microtasks only: timers are fake). */
async function settle() {
  for (let i = 0; i < 10; i++) await tick();
  flushSync();
}

function type(el: HTMLTextAreaElement, value: string) {
  el.value = value;
  el.dispatchEvent(new Event('input', { bubbles: true }));
  flushSync();
}

let target: HTMLElement;
let app: ReturnType<typeof mount> | null = null;

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
  target = document.createElement('div');
  document.body.appendChild(target);
  for (const m of Object.values(mocks)) m.mockReset();
});

afterEach(async () => {
  if (app) await unmount(app);
  app = null;
  target.remove();
  vi.useRealTimers();
});

describe('meeting context editor', () => {
  beforeEach(() => {
    mocks.getMeetingContext.mockResolvedValue(context());
    mocks.setMeetingContext.mockImplementation(async (_id: string, text: string, template: string | null) => context({ text: text.trim(), template }));
  });

  async function open() {
    app = mount(ContextEditor, { target, props: { meetingId: 'synthetic-nova' } });
    await settle();
    return target.querySelector('textarea')!;
  }

  it('saves the typed text when the editor is removed without a blur', async () => {
    const field = await open();
    field.focus();
    type(field, 'Point Nova : vérifier la TVA belge.');
    await unmount(app!);
    app = null;
    await settle();
    expect(mocks.setMeetingContext).toHaveBeenCalledTimes(1);
    expect(mocks.setMeetingContext).toHaveBeenCalledWith('synthetic-nova', 'Point Nova : vérifier la TVA belge.', null);
  });

  it('saves once after a pause in typing, with the latest text', async () => {
    const field = await open();
    field.focus();
    type(field, 'Point');
    vi.advanceTimersByTime(400);
    type(field, 'Point Nova');
    vi.advanceTimersByTime(400);
    type(field, 'Point Nova : TVA');
    vi.advanceTimersByTime(400);
    expect(mocks.setMeetingContext).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1000);
    await settle();
    expect(mocks.setMeetingContext).toHaveBeenCalledTimes(1);
    expect(mocks.setMeetingContext).toHaveBeenCalledWith('synthetic-nova', 'Point Nova : TVA', null);
    // Already saved: neither the blur nor leaving saves it again.
    field.blur();
    await unmount(app!);
    app = null;
    await settle();
    expect(mocks.setMeetingContext).toHaveBeenCalledTimes(1);
  });

  it('sends the saves one at a time, so an older one never lands last', async () => {
    let answer: () => void = () => {};
    mocks.setMeetingContext.mockImplementationOnce(
      (_id: string, text: string) => new Promise<MeetingContext>((r) => (answer = () => r(context({ text })))),
    );
    const field = await open();
    field.focus();
    type(field, 'Première version');
    vi.advanceTimersByTime(1000);
    await settle();
    expect(mocks.setMeetingContext).toHaveBeenCalledTimes(1);
    // More text while the first save is on its way: the second waits for it.
    type(field, 'Deuxième version');
    field.blur();
    await settle();
    expect(mocks.setMeetingContext).toHaveBeenCalledTimes(1);
    answer();
    await settle();
    expect(mocks.setMeetingContext).toHaveBeenCalledTimes(2);
    expect(mocks.setMeetingContext).toHaveBeenLastCalledWith('synthetic-nova', 'Deuxième version', null);
    expect(field.value).toBe('Deuxième version');
  });
});

describe('project base context', () => {
  beforeEach(() => {
    router.route = { path: '/projects/7', parts: ['projects', '7'], query: { tab: 'context' } };
    mocks.getProject.mockResolvedValue(project());
    mocks.updateProject.mockImplementation(async (id: number, name: string, ctx: string, template: string | null, language: string | null) =>
      project({ id, name, context: ctx.trim(), template, language }),
    );
  });

  async function open() {
    app = mount(ProjectDetailView, { target, props: { id: 7 } });
    await settle();
    return target.querySelector<HTMLTextAreaElement>('#pctx-7')!;
  }

  it('saves the typed text when the page is left without a blur', async () => {
    const field = await open();
    field.focus();
    type(field, 'Refonte Nova : mise en production fin mars.');
    await unmount(app!);
    app = null;
    await settle();
    expect(mocks.updateProject).toHaveBeenCalledTimes(1);
    expect(mocks.updateProject).toHaveBeenCalledWith(7, 'Synthetic Nova', 'Refonte Nova : mise en production fin mars.', null, null);
  });

  it('saves once after a pause in typing, and keeps what is in the field', async () => {
    const field = await open();
    field.focus();
    type(field, 'Refonte');
    vi.advanceTimersByTime(500);
    type(field, 'Refonte Nova ');
    expect(mocks.updateProject).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1000);
    await settle();
    expect(mocks.updateProject).toHaveBeenCalledTimes(1);
    expect(mocks.updateProject).toHaveBeenCalledWith(7, 'Synthetic Nova', 'Refonte Nova ', null, null);
    // The saved text is trimmed, but the field being typed in keeps its trailing space.
    expect(field.value).toBe('Refonte Nova ');
    field.blur();
    await unmount(app!);
    app = null;
    await settle();
    expect(mocks.updateProject).toHaveBeenCalledTimes(1);
  });
});
