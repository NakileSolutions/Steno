import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Permissions } from '../types';
import { formatShortcut, globalShortcutsUsable } from '../listening';
import { prefs, setShortcutPermissions, stopHint, toggleShortcut } from '../prefs.svelte';

const mocks = vi.hoisted(() => ({ getPermissions: vi.fn(), getSettings: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onResync: () => () => {},
  onEvent: () => () => {},
}));

const perms = (p: Partial<Permissions>) => p as Permissions;
const wayland = perms({ platform: 'linux', session: 'wayland', global_shortcuts: false });
const x11 = perms({ platform: 'linux', session: 'x11', global_shortcuts: true });
const x11Failed = perms({ platform: 'linux', session: 'x11', global_shortcuts: false });
const macos = perms({ platform: 'macos' });

describe('globalShortcutsUsable', () => {
  it('is false under Wayland and when registration failed', () => {
    expect(globalShortcutsUsable(wayland)).toBe(false);
    expect(globalShortcutsUsable(perms({ session: 'wayland' }))).toBe(false);
    expect(globalShortcutsUsable(x11Failed)).toBe(false);
  });

  it('is true on X11, on macOS, and while the state is unknown', () => {
    expect(globalShortcutsUsable(x11)).toBe(true);
    expect(globalShortcutsUsable(macos)).toBe(true);
    expect(globalShortcutsUsable(perms({ session: 'x11', global_shortcuts: null }))).toBe(true);
    expect(globalShortcutsUsable(null)).toBe(true);
  });
});

describe('stop hint (menu bar panel, Live screen)', () => {
  beforeEach(() => {
    prefs.toggle = 'Ctrl+Alt+S';
  });
  afterEach(() => setShortcutPermissions(null));

  const key = () => formatShortcut('Ctrl+Alt+S');

  it('names the toggle shortcut where global shortcuts work', () => {
    setShortcutPermissions(x11);
    expect(toggleShortcut()).toBe(key());
    expect(stopHint()).toContain(key());
    setShortcutPermissions(macos);
    expect(stopHint()).toContain(key());
  });

  it('does not name a shortcut that does nothing (Wayland, registration failed)', () => {
    for (const p of [wayland, x11Failed]) {
      setShortcutPermissions(p);
      expect(toggleShortcut()).toBe('');
      expect(stopHint()).not.toContain(key());
      expect(stopHint()).toBe(stopHintWithout());
    }
  });

  /** The hint for "no shortcut configured", computed through the same code. */
  function stopHintWithout(): string {
    const saved = prefs.toggle;
    setShortcutPermissions(null);
    prefs.toggle = '';
    const h = stopHint();
    prefs.toggle = saved;
    return h;
  }
});

describe('loadPrefs', () => {
  it('asks the core whether global shortcuts work', async () => {
    vi.resetModules();
    mocks.getSettings.mockRejectedValue(new Error('no settings in this test'));
    mocks.getPermissions.mockResolvedValue(wayland);
    const m = await import('../prefs.svelte');
    m.prefs.toggle = 'Ctrl+Alt+S';
    expect(m.toggleShortcut()).not.toBe('');
    m.loadPrefs();
    await vi.waitFor(() => expect(m.toggleShortcut()).toBe(''));
    expect(mocks.getPermissions).toHaveBeenCalled();
  });
});
