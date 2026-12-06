import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Upcoming } from '../types';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import { toasts } from '../ui.svelte';
import Meetings from '../../routes/Meetings.svelte';

const mocks = vi.hoisted(() => ({
  listMeetings: vi.fn(),
  upcoming: vi.fn(),
  requestPermission: vi.fn(),
  openPermissionSettings: vi.fn(),
}));
vi.mock('../api', () => ({
  isTauri: false,
  fileBase64: async () => '',
  // Every other call answers nothing: the calendar link only needs the ones above.
  api: new Proxy(
    {},
    { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => (k === 'suggestProjects' ? [] : null)) },
  ),
  onEvent: () => () => {},
}));

/** What macOS answers about calendar access, changed by the test as the user answers. */
let calendar: Upcoming['calendar'];
const EVENT = {
  id: 'evt-synthetic-1', title: 'Revue Nova', start: '2026-12-07T10:00:00+01:00', end: '2026-12-07T10:30:00+01:00',
  all_day: false, location: null, url: null, notes: null, calendar: 'Travail', attendees: [], series: null, meeting_id: null,
};

let component: ReturnType<typeof mount> | undefined;
let target: HTMLElement;

/** Advances the fake clock, lets the API answers settle, then updates the DOM. */
async function settle(ms = 0) {
  await vi.advanceTimersByTimeAsync(ms);
  for (let i = 0; i < 6; i++) {
    await vi.advanceTimersByTimeAsync(0);
    flushSync();
  }
  await tick();
}

const button = (text: string) => [...target.querySelectorAll('button')].find((b) => b.textContent?.trim() === text);
const CONNECT = 'Afficher les réunions de mon calendrier';
const SETTINGS = 'Autoriser l’accès au calendrier dans les Réglages Système';
const events = () => [...target.querySelectorAll('.mitem.event .title')].map((e) => e.textContent?.trim());

beforeEach(() => {
  vi.useFakeTimers();
  target = document.createElement('div');
  document.body.appendChild(target);
  location.hash = '#/meetings';
  router.route = { path: '/meetings', parts: ['meetings'], query: {} };
  for (const m of Object.values(mocks)) m.mockReset();
  calendar = 'unknown';
  mocks.listMeetings.mockResolvedValue([]);
  mocks.upcoming.mockImplementation(async () => ({ planned: [], events: calendar === 'granted' ? [{ ...EVENT }] : [], calendar }));
  mocks.requestPermission.mockResolvedValue(null);
  mocks.openPermissionSettings.mockResolvedValue(null);
  toasts.list = [];
  projects.list = [];
  projects.loaded = true;
});

afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target.remove();
  vi.useRealTimers();
});

describe('connecting the calendar', () => {
  it('shows the events once access is granted, even long after the click', async () => {
    component = mount(Meetings, { target });
    await settle();
    button(CONNECT)!.click();
    await settle();
    expect(mocks.requestPermission).toHaveBeenCalledWith('calendar');

    // The user reads the macOS prompt for a while before answering.
    await settle(4000);
    expect(button(CONNECT)).toBeDefined();
    calendar = 'granted';
    await settle(1000);

    expect(events()).toEqual(['Revue Nova']);
    expect(button(CONNECT)).toBeUndefined();
    // The state changed: no more polling.
    const calls = mocks.upcoming.mock.calls.length;
    await settle(5000);
    expect(mocks.upcoming.mock.calls.length).toBe(calls);
  });

  it('gives up after a minute without an answer', async () => {
    component = mount(Meetings, { target });
    await settle();
    button(CONNECT)!.click();
    await settle(61_000);
    const calls = mocks.upcoming.mock.calls.length;
    await settle(10_000);
    expect(mocks.upcoming.mock.calls.length).toBe(calls);
  });

  it('points to System Settings once access is denied, instead of asking again', async () => {
    component = mount(Meetings, { target });
    await settle();
    button(CONNECT)!.click();
    await settle(2000);
    calendar = 'denied';
    await settle(1000);

    expect(button(CONNECT)).toBeUndefined();
    button(SETTINGS)!.click();
    await settle();
    expect(mocks.openPermissionSettings).toHaveBeenCalledWith('calendar');
    expect(mocks.requestPermission).toHaveBeenCalledTimes(1);

    // The user turns Sténo on in System Settings and comes back.
    calendar = 'granted';
    await settle(1000);
    expect(events()).toEqual(['Revue Nova']);
  });

  it('stops polling when the screen is left', async () => {
    component = mount(Meetings, { target });
    await settle();
    button(CONNECT)!.click();
    await settle(2000);
    await unmount(component);
    component = undefined;
    const calls = mocks.upcoming.mock.calls.length;
    await settle(10_000);
    expect(mocks.upcoming.mock.calls.length).toBe(calls);
  });

  it('refreshes when the window gets the focus back', async () => {
    calendar = 'denied';
    component = mount(Meetings, { target });
    await settle();
    expect(button(SETTINGS)).toBeDefined();
    calendar = 'granted';
    window.dispatchEvent(new Event('focus'));
    await settle();
    expect(events()).toEqual(['Revue Nova']);
  });
});
