import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Permissions as Perms } from '../types';
import Permissions from '../components/Permissions.svelte';

const mocks = vi.hoisted(() => ({ getPermissions: vi.fn(), requestPermission: vi.fn(), openPermissionSettings: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  api: {
    getPermissions: () => mocks.getPermissions(),
    requestPermission: (...args: unknown[]) => mocks.requestPermission(...args),
    openPermissionSettings: (...args: unknown[]) => mocks.openPermissionSettings(...args),
  },
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const allGranted: Perms = { microphone: 'granted', system_audio: 'granted', accessibility: 'granted', calendar: 'granted', available: true };
const calendarMissing: Perms = { ...allGranted, calendar: 'unknown' };

let hidden = false;
let component: ReturnType<typeof mount> | undefined;
let target: HTMLElement;

function setHidden(value: boolean) {
  hidden = value;
  document.dispatchEvent(new Event('visibilitychange'));
}

/** Advances the fake clock and lets the API answers settle. */
async function advance(ms: number) {
  await vi.advanceTimersByTimeAsync(ms);
  flushSync();
}

function render() {
  target = document.createElement('div');
  document.body.appendChild(target);
  component = mount(Permissions, { target });
}

const button = (name: string) => [...target.querySelectorAll('button')].find((b) => b.textContent?.trim() === name);

beforeEach(() => {
  vi.useFakeTimers();
  hidden = false;
  Object.defineProperty(document, 'hidden', { configurable: true, get: () => hidden });
  mocks.getPermissions.mockReset();
  mocks.requestPermission.mockReset().mockResolvedValue(null);
  mocks.openPermissionSettings.mockReset().mockResolvedValue(null);
});

afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target.remove();
  vi.useRealTimers();
  delete (document as { hidden?: boolean }).hidden;
});

describe('permissions panel polling', () => {
  it('keeps polling while a permission is missing and the window is visible', async () => {
    mocks.getPermissions.mockResolvedValue(calendarMissing);
    render();
    await advance(0);
    expect(mocks.getPermissions).toHaveBeenCalledTimes(1);

    await advance(15_000);
    expect(mocks.getPermissions.mock.calls.length).toBeGreaterThanOrEqual(9);
  });

  it('stops polling while the window is hidden, and refreshes once it is visible again', async () => {
    mocks.getPermissions.mockResolvedValue(calendarMissing);
    render();
    await advance(0);

    setHidden(true);
    const before = mocks.getPermissions.mock.calls.length;
    await advance(60_000);
    expect(mocks.getPermissions).toHaveBeenCalledTimes(before);

    setHidden(false);
    await advance(0);
    expect(mocks.getPermissions).toHaveBeenCalledTimes(before + 1);

    // Still missing: polling resumes.
    await advance(3_000);
    expect(mocks.getPermissions.mock.calls.length).toBeGreaterThan(before + 1);
  });

  it('stops polling once every permission is granted, and still refreshes on focus', async () => {
    mocks.getPermissions.mockResolvedValue(allGranted);
    render();
    await advance(0);
    expect(mocks.getPermissions).toHaveBeenCalledTimes(1);

    await advance(60_000);
    expect(mocks.getPermissions).toHaveBeenCalledTimes(1);

    window.dispatchEvent(new Event('focus'));
    await advance(0);
    expect(mocks.getPermissions).toHaveBeenCalledTimes(2);
    await advance(60_000);
    expect(mocks.getPermissions).toHaveBeenCalledTimes(2);
  });

  it('stops polling when the last missing permission gets granted', async () => {
    mocks.getPermissions.mockResolvedValue(calendarMissing);
    render();
    await advance(3_000);
    mocks.getPermissions.mockResolvedValue(allGranted);
    await advance(3_000);
    const after = mocks.getPermissions.mock.calls.length;

    await advance(60_000);
    expect(mocks.getPermissions).toHaveBeenCalledTimes(after);
  });

  it('polls for a short while after opening the system settings, even with everything granted', async () => {
    mocks.getPermissions.mockResolvedValue(allGranted);
    render();
    await advance(0);
    expect(mocks.getPermissions).toHaveBeenCalledTimes(1);

    button('Réglages Système')!.click();
    await advance(0);
    expect(mocks.openPermissionSettings).toHaveBeenCalledTimes(1);
    await advance(10_000);
    expect(mocks.getPermissions.mock.calls.length).toBeGreaterThanOrEqual(5);

    // The window ends: polling stops again.
    await advance(60_000);
    const settled = mocks.getPermissions.mock.calls.length;
    await advance(60_000);
    expect(mocks.getPermissions).toHaveBeenCalledTimes(settled);
  });

  it('stops polling and listening once unmounted', async () => {
    mocks.getPermissions.mockResolvedValue(calendarMissing);
    render();
    await advance(0);
    await unmount(component!);
    component = undefined;
    const before = mocks.getPermissions.mock.calls.length;

    setHidden(true);
    setHidden(false);
    window.dispatchEvent(new Event('focus'));
    await advance(60_000);
    expect(mocks.getPermissions).toHaveBeenCalledTimes(before);
  });
});
