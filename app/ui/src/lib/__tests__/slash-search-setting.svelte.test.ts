import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { defaultSettings } from '../mock-data';
import { prefs, setPrefs } from '../prefs.svelte';
import { navigate, router } from '../router.svelte';
import type { Settings } from '../types';
import App from '../../App.svelte';
import ProfileSection from '../../routes/settings/ProfileSection.svelte';

// The single-key "/" shortcut (issue #271, WCAG 2.1.4) can be turned off in Settings → Profile:
// once off, "/" no longer leaves the current screen. Runs on the fake backend.

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
});
afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
  prefs.slashSearch = true;
});

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

function withSlash(on: boolean | undefined): Settings {
  const s = defaultSettings();
  if (on === undefined) delete s.profile.slash_search;
  else s.profile.slash_search = on;
  return s;
}

const slash = () => window.dispatchEvent(new KeyboardEvent('keydown', { key: '/', bubbles: true, cancelable: true }));

describe('"/" search shortcut', () => {
  it('is on for settings saved before it existed', () => {
    setPrefs(withSlash(undefined));
    expect(prefs.slashSearch).toBe(true);
    setPrefs(withSlash(false));
    expect(prefs.slashSearch).toBe(false);
  });

  it('goes to Search when on, stays on the current screen when off', async () => {
    component = mount(App, { target });
    await settle();
    navigate('/settings');
    await settle();

    setPrefs(withSlash(false));
    slash();
    await settle();
    expect(router.route.path).toBe('/settings');

    setPrefs(withSlash(true));
    slash();
    await settle();
    expect(router.route.path).toBe('/search');
  });

  it('is a switch in Settings → Profile', async () => {
    const settings = $state(withSlash(undefined));
    component = mount(ProfileSection, { target, props: { settings } });
    await settle();
    const toggle = [...target.querySelectorAll('label.toggle')].find((l) => l.textContent?.includes('Touche « / » pour chercher'))!;
    const input = toggle.querySelector<HTMLInputElement>('input[role="switch"]')!;
    expect(input.checked).toBe(true);
    input.click();
    flushSync();
    expect(settings.profile.slash_search).toBe(false);
  });
});
