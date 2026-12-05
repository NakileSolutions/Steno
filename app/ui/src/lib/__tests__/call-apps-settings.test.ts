import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it } from 'vitest';
import { defaultSettings } from '../mock-data';
import { setLang } from '../i18n.svelte';
import type { Settings } from '../types';
import CallApps from '../../routes/settings/CallApps.svelte';

// The built-in browser entry is saved by the core with its French name (#434).

let component: ReturnType<typeof mount> | null = null;
afterEach(() => {
  if (component) unmount(component);
  component = null;
  document.body.innerHTML = '';
  setLang('fr');
});

function show(settings: Settings): HTMLElement {
  const target = document.createElement('div');
  document.body.appendChild(target);
  component = mount(CallApps, { target, props: { settings } });
  flushSync();
  return target;
}

describe('Settings → call apps in English', () => {
  it('shows the built-in browser entry translated, in its label and accessible name', () => {
    setLang('en');
    const settings = defaultSettings();
    const el = show(settings);
    const row = el.querySelector('[data-app="browser"]') as HTMLElement;
    expect(row.querySelector('.ellipsis')?.textContent).toBe('Browser (Google Meet…)');
    expect(row.querySelector('[role="switch"]')?.getAttribute('aria-label')).toBe('Watch Browser (Google Meet…)');
  });

  it('keeps a renamed entry as typed', () => {
    setLang('en');
    const settings = defaultSettings();
    settings.audio.call_apps = settings.audio.call_apps.map((a) => (a.id === 'browser' ? { ...a, name: 'Navigateur maison' } : a));
    const row = show(settings).querySelector('[data-app="browser"]') as HTMLElement;
    expect(row.querySelector('.ellipsis')?.textContent).toBe('Navigateur maison');
  });
});
