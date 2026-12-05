import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting, Settings } from '../types';
import { live } from '../live.svelte';
import { router } from '../router.svelte';
import { DEFAULT_REPORT_SETTINGS } from '../listening';
import { stopDialog as dialogState } from '../stop.svelte';
import Shell from '../../routes/Shell.svelte';

// "Proposer contexte, documents et format à l'arrêt" must apply to every stop control of the
// main window (issue #478): the Live button, the sidebar button and the ⌘K palette.

const env = vi.hoisted(() => ({ askOnStop: true }));
const mocks = vi.hoisted(() => ({ stopMeeting: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  openExternal: async () => {},
  fileBase64: async () => '',
  api: new Proxy(
    {},
    {
      get: (_, k: string) => {
        if (k === 'stopMeeting') return () => mocks.stopMeeting();
        if (k === 'getSettings') return async () => ({ report: { ...DEFAULT_REPORT_SETTINGS, ask_context_on_stop: env.askOnStop } }) as unknown as Settings;
        if (k === 'getMeetingContext') return async (id: string) => ({ meeting_id: id, text: '', template: null, files: [], report_at: null, quota: null, in_progress: [], failure: null });
        // Screens opened after the stop: no calendar, and the meeting page shows its error state.
        if (k === 'upcoming' || k === 'getMeeting') return async () => Promise.reject(new Error('not in this test'));
        if (k === 'getUpdateStatus') return async () => ({ state: 'idle' });
        // Every other call answers an empty list: these screens only need the ones above.
        return async () => [];
      },
    },
  ),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const meeting = (extra: Partial<Meeting> = {}): Meeting => ({
  id: 'synthetic-standup', title: 'Synthetic standup', title_source: 'user', started_at: '2026-11-24T10:00:00+01:00',
  ended_at: null, status: 'live', confidential: false, agent_provider: null, correlation: 'off', call_app: null, project_id: null,
  ...extra,
});

let component: ReturnType<typeof mount> | undefined;
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 8; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

async function render(m: Meeting) {
  live.s = { ...live.s, meeting: m, state: 'listening' };
  target = document.createElement('div');
  document.body.appendChild(target);
  component = mount(Shell, { target });
  await settle();
}

const stopDialog = () => [...document.querySelectorAll('dialog')].find((d) => d.open && d.querySelector('#ctxdlg-title'));
const sidebarStop = () => target.querySelector<HTMLButtonElement>('button.start.stop');

async function stopFromPalette() {
  window.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', metaKey: true }));
  await settle();
  const item = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find((o) => o.textContent?.includes('Arrêter l’écoute'));
  expect(item).toBeTruthy();
  item!.click();
  await settle();
}

beforeEach(() => {
  env.askOnStop = true;
  dialogState.open = false;
  dialogState.meetingId = null;
  mocks.stopMeeting.mockReset().mockResolvedValue(null);
  location.hash = '#/actions';
  router.route = { path: '/actions', parts: ['actions'], query: {} };
  // jsdom has no modal dialogs.
  HTMLDialogElement.prototype.showModal = function (this: HTMLDialogElement) {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function (this: HTMLDialogElement) {
    this.open = false;
  };
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
  vi.stubGlobal('requestAnimationFrame', () => 0);
  vi.stubGlobal('cancelAnimationFrame', () => {});
  Element.prototype.scrollIntoView ??= () => {};
});

afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target.remove();
  live.s = { ...live.s, meeting: null, state: 'idle' };
  vi.unstubAllGlobals();
});

describe('stopping from the sidebar or the command palette (#478)', () => {
  it('sidebar stop with the setting on: proposes context first, then stops and opens the meeting', async () => {
    await render(meeting());
    sidebarStop()!.click();
    await settle();
    const dlg = stopDialog();
    expect(dlg).toBeTruthy();
    expect(mocks.stopMeeting).not.toHaveBeenCalled();

    [...dlg!.querySelectorAll('button')].find((b) => b.textContent?.includes('Arrêter et rédiger'))!.click();
    await settle();
    expect(mocks.stopMeeting).toHaveBeenCalledTimes(1);
    expect(router.route.path).toBe('/meetings/synthetic-standup');
  });

  it('palette stop with the setting on: proposes context first', async () => {
    await render(meeting());
    await stopFromPalette();
    expect(stopDialog()).toBeTruthy();
    expect(mocks.stopMeeting).not.toHaveBeenCalled();
  });

  it('setting off: the sidebar stops at once and opens the meeting page', async () => {
    env.askOnStop = false;
    await render(meeting());
    sidebarStop()!.click();
    await settle();
    expect(stopDialog()).toBeUndefined();
    expect(mocks.stopMeeting).toHaveBeenCalledTimes(1);
    expect(router.route.path).toBe('/meetings/synthetic-standup');
  });

  it('setting off: the palette stops at once and opens the meeting page', async () => {
    env.askOnStop = false;
    await render(meeting());
    await stopFromPalette();
    expect(stopDialog()).toBeUndefined();
    expect(mocks.stopMeeting).toHaveBeenCalledTimes(1);
    expect(router.route.path).toBe('/meetings/synthetic-standup');
  });

  it('confidential meeting: no dialog, even with the setting on', async () => {
    await render(meeting({ confidential: true }));
    sidebarStop()!.click();
    await settle();
    expect(stopDialog()).toBeUndefined();
    expect(mocks.stopMeeting).toHaveBeenCalledTimes(1);
  });
});
