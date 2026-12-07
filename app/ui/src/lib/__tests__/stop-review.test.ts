import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting, Settings } from '../types';
import { live } from '../live.svelte';
import { router } from '../router.svelte';
import { DEFAULT_REPORT_SETTINGS } from '../listening';
import { stopDialog as dialogState } from '../stop.svelte';
import Shell from '../../routes/Shell.svelte';

// Stop first, ask after: every stop control stops at once (#478 covers the sidebar and the ⌘K
// palette), and the window then shows when the core asks for it, also for a stop made elsewhere
// (menu bar, island, shortcut, voice). The core decides whether to ask (setting, confidential).

const env = vi.hoisted(() => ({
  report: {} as Record<string, unknown>,
  /** What `take_stop_prompt` answers once. */
  prompt: null as string | null,
  /** The core asks after a stop made in this window. */
  asks: true,
  /** What the core says about resuming the meeting. */
  resumableUntil: null as string | null,
  handlers: new Map<string, (p: unknown) => void>(),
}));
const mocks = vi.hoisted(() => ({ stopMeeting: vi.fn(), reportNow: vi.fn(), saveSettings: vi.fn(), resume: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  openExternal: async () => {},
  fileBase64: async () => '',
  api: new Proxy(
    {},
    {
      get: (_, k: string) => {
        if (k === 'stopMeeting')
          return async () => {
            mocks.stopMeeting();
            if (env.asks) {
              env.prompt = 'synthetic-standup';
              env.handlers.get('steno://stop-prompt')?.(null);
            }
            return null;
          };
        if (k === 'takeStopPrompt')
          return async () => {
            const id = env.prompt;
            env.prompt = null;
            return id;
          };
        if (k === 'reportNow') return async (id: string) => mocks.reportNow(id);
        if (k === 'saveSettings') return async (s: Settings) => mocks.saveSettings(s);
        if (k === 'getSettings') return async () => ({ report: env.report }) as unknown as Settings;
        if (k === 'getMeetingContext') return async (id: string) => ({ meeting_id: id, text: '', template: null, files: [], report_at: null, quota: null, in_progress: [], failure: null, resumable_until: env.resumableUntil });
        if (k === 'resumeStoppedMeeting') return async (id: string) => mocks.resume(id);
        // Screens opened after the stop: no calendar, and the meeting page shows its error state.
        if (k === 'upcoming' || k === 'getMeeting') return async () => Promise.reject(new Error('not in this test'));
        if (k === 'getUpdateStatus') return async () => ({ state: 'idle' });
        // Every other call answers an empty list: these screens only need the ones above.
        return async () => [];
      },
    },
  ),
  onEvent: (name: string, cb: (p: unknown) => void) => {
    env.handlers.set(name, cb);
    return () => env.handlers.delete(name);
  },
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

async function render(m: Meeting | null) {
  live.s = { ...live.s, meeting: m, state: m ? 'listening' : 'idle' };
  target = document.createElement('div');
  document.body.appendChild(target);
  component = mount(Shell, { target });
  await settle();
}

const stopDialog = () => [...document.querySelectorAll('dialog')].find((d) => d.open && d.querySelector('#ctxdlg-title'));
const sidebarStop = () => target.querySelector<HTMLButtonElement>('button.start.stop');
const button = (label: string) => [...stopDialog()!.querySelectorAll('button')].find((b) => b.textContent?.trim() === label)!;

async function stopFromPalette() {
  window.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', metaKey: true }));
  await settle();
  const item = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find((o) => o.textContent?.includes('Arrêter l’écoute'));
  expect(item).toBeTruthy();
  item!.click();
  await settle();
}

beforeEach(() => {
  env.report = { ...DEFAULT_REPORT_SETTINGS };
  env.prompt = null;
  env.asks = true;
  env.resumableUntil = null;
  env.handlers.clear();
  dialogState.open = false;
  dialogState.meetingId = null;
  for (const m of Object.values(mocks)) m.mockReset();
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

describe('stop first, then the window', () => {
  it('sidebar stop: stops at once, opens the meeting and the window; "Later" writes nothing', async () => {
    await render(meeting());
    sidebarStop()!.click();
    await settle();
    expect(mocks.stopMeeting).toHaveBeenCalledTimes(1);
    expect(router.route.path).toBe('/meetings/synthetic-standup');
    const dlg = stopDialog()!;
    expect(dlg.textContent).toContain('maintenant ou plus tard');
    expect([...dlg.querySelectorAll('button')].map((b) => b.textContent?.trim())).not.toContain('Continuer l’écoute');

    button('Plus tard').click();
    await settle();
    expect(stopDialog()).toBeUndefined();
    expect(mocks.reportNow).not.toHaveBeenCalled();
    expect(mocks.saveSettings).not.toHaveBeenCalled();
  });

  it('palette stop, then "Write now" asks for the summary', async () => {
    await render(meeting());
    await stopFromPalette();
    expect(mocks.stopMeeting).toHaveBeenCalledTimes(1);
    button('Rédiger maintenant').click();
    await settle();
    expect(mocks.reportNow).toHaveBeenCalledWith('synthetic-standup');
    expect(stopDialog()).toBeUndefined();
  });

  it('"Don’t ask again" turns the window off', async () => {
    await render(meeting());
    sidebarStop()!.click();
    await settle();
    stopDialog()!.querySelector<HTMLInputElement>('.dont input')!.click();
    button('Plus tard').click();
    await settle();
    expect(mocks.saveSettings).toHaveBeenCalledWith({ report: { ...DEFAULT_REPORT_SETTINGS, ask_context_on_stop: false } });
  });

  it('automatic writing: the window says when it happens', async () => {
    env.report = { ...DEFAULT_REPORT_SETTINGS, auto_summary: true, context_delay_s: 120 };
    await render(meeting());
    sidebarStop()!.click();
    await settle();
    expect(stopDialog()!.textContent).toContain('2 min après la fin');
  });

  it('the core does not ask (setting off, confidential meeting): only the meeting page opens', async () => {
    env.asks = false;
    await render(meeting());
    sidebarStop()!.click();
    await settle();
    expect(mocks.stopMeeting).toHaveBeenCalledTimes(1);
    expect(router.route.path).toBe('/meetings/synthetic-standup');
    expect(stopDialog()).toBeUndefined();
  });

  it('a stop made elsewhere opens the window', async () => {
    await render(null);
    expect(stopDialog()).toBeUndefined();
    env.prompt = 'synthetic-standup';
    env.handlers.get('steno://stop-prompt')!(null);
    await settle();
    expect(router.route.path).toBe('/meetings/synthetic-standup');
    expect(stopDialog()).toBeTruthy();
    expect(mocks.stopMeeting).not.toHaveBeenCalled();
  });

  it('a window created by the stop finds the request when it starts', async () => {
    env.prompt = 'synthetic-standup';
    await render(null);
    expect(router.route.path).toBe('/meetings/synthetic-standup');
    expect(stopDialog()).toBeTruthy();
  });

  it('"Resume listening" only while the core allows it: resumes and shows the live screen', async () => {
    await render(meeting());
    sidebarStop()!.click();
    await settle();
    expect(button('Reprendre l’écoute')).toBeUndefined();
    button('Plus tard').click();
    await settle();

    env.resumableUntil = '2099-01-01T00:00:00Z';
    sidebarStop()!.click();
    await settle();
    expect(mocks.resume).not.toHaveBeenCalled();
    button('Reprendre l’écoute').click();
    await settle();
    expect(mocks.resume).toHaveBeenCalledWith('synthetic-standup');
    expect(mocks.reportNow).not.toHaveBeenCalled();
    expect(router.route.path).toBe('/live');
    expect(stopDialog()).toBeUndefined();
  });
});
