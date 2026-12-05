import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Permissions } from '../types';
import DesktopShortcuts from '../components/DesktopShortcuts.svelte';

// Linux desktop shortcuts note: on X11 with working global shortcuts, Settings → Permissions
// (`always`) says they work instead of claiming they are unavailable (#418).

const mocks = vi.hoisted(() => ({ getPermissions: vi.fn() }));
vi.mock('../platform', async (orig) => ({ ...(await orig<typeof import('../platform')>()), isLinux: true, isMac: false }));
vi.mock('../api', () => ({
  isTauri: false,
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onEvent: () => () => {},
  onResync: () => () => {},
  openExternal: () => {},
}));

const linux = (p: Partial<Permissions>): Permissions =>
  ({
    microphone: 'granted',
    system_audio: 'granted',
    accessibility: 'granted',
    available: true,
    platform: 'linux',
    app_command: '/usr/bin/steno-app',
    ...p,
  }) as Permissions;

let target: HTMLElement;
let component: ReturnType<typeof mount> | null = null;

async function render(perms: Permissions, always: boolean) {
  mocks.getPermissions.mockResolvedValue(perms);
  component = mount(DesktopShortcuts, { target, props: { always } });
  for (let i = 0; i < 4; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
  return target.textContent ?? '';
}

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
});

describe('DesktopShortcuts', () => {
  it('says the shortcuts work on X11 when they are registered (always shown)', async () => {
    const text = await render(linux({ session: 'x11', global_shortcuts: true }), true);
    expect(text).toContain('Les raccourcis globaux de Sténo fonctionnent.');
    expect(text).toContain('mais pas celles de Sténo');
    expect(text).not.toContain('indisponibles');
    expect(text).not.toContain('Wayland');
    expect(text).toContain('/usr/bin/steno-app --toggle');
  });

  it('stays hidden on X11 with working shortcuts when not forced', async () => {
    const text = await render(linux({ session: 'x11', global_shortcuts: true }), false);
    expect(target.querySelector('.dsc')).toBeNull();
    expect(text).toBe('');
  });

  it('says they are unavailable when the app could not register them', async () => {
    const text = await render(linux({ session: 'x11', global_shortcuts: false }), true);
    expect(text).toContain('Raccourcis globaux indisponibles.');
  });

  it('keeps the Wayland text on Wayland', async () => {
    const text = await render(linux({ session: 'wayland', global_shortcuts: false }), true);
    expect(text).toContain('Session Wayland');
    expect(text).not.toContain('fonctionnent.');
  });
});
