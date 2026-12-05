import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Settings } from '../types';
import { defaultSettings } from '../mock-data';
import ProfileSection from '../../routes/settings/ProfileSection.svelte';
import VoiceSection from '../../routes/settings/VoiceSection.svelte';
import Actions from '../../routes/Actions.svelte';

// Segmented controls exposed as `radiogroup` / `tablist` follow the WAI-ARIA keyboard pattern
// (issue #296): one Tab stop (the selected item), arrow keys move the selection and the focus,
// Home and End go to the ends.

vi.mock('../api', () => ({
  isTauri: false,
  // Every other call answers an empty list: these screens only need to render.
  api: new Proxy({}, { get: (_, k) => (k === 'listAudioDevices' ? async () => ({ inputs: [], outputs: [] }) : async () => []) }),
  onEvent: () => () => {},
  onResync: () => () => {},
  openExternal: () => {},
}));

let app: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
});
afterEach(() => {
  if (app) unmount(app);
  app = null;
  target.remove();
});

async function settle() {
  for (let i = 0; i < 3; i++) await tick();
  flushSync();
}
function key(el: Element, k: string) {
  el.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
  flushSync();
}
const group = (label: string) => target.querySelector<HTMLElement>(`[aria-label="${label}"]`)!;
const items = (g: HTMLElement) => [...g.querySelectorAll<HTMLButtonElement>('[role=radio], [role=tab]')];
const focused = () => document.activeElement?.textContent?.trim();
const tabStops = (g: HTMLElement) => items(g).filter((b) => b.tabIndex === 0).map((b) => b.textContent?.trim());

describe('Appearance radio group (Settings, Profile)', () => {
  let settings: Settings;
  beforeEach(async () => {
    const fresh = $state(defaultSettings());
    settings = fresh;
    settings.profile.theme = 'auto';
    app = mount(ProfileSection, { target, props: { settings } });
    await settle();
  });

  it('is a single Tab stop, on the selected option', () => {
    expect(tabStops(group('Apparence'))).toEqual(['Auto']);
  });

  it('moves the selection and the focus with the arrow keys, Home and End', async () => {
    const g = group('Apparence');
    items(g)[0].focus();
    key(document.activeElement!, 'ArrowRight');
    await settle();
    expect(focused()).toBe('Clair');
    expect(settings.profile.theme).toBe('light');
    expect(items(g)[1].getAttribute('aria-checked')).toBe('true');
    expect(tabStops(g)).toEqual(['Clair']);

    key(document.activeElement!, 'ArrowDown');
    await settle();
    expect(focused()).toBe('Sombre');
    expect(settings.profile.theme).toBe('dark');

    // Wraps around at the end, and back.
    key(document.activeElement!, 'ArrowRight');
    await settle();
    expect(focused()).toBe('Auto');
    key(document.activeElement!, 'ArrowLeft');
    await settle();
    expect(focused()).toBe('Sombre');
    key(document.activeElement!, 'ArrowUp');
    await settle();
    expect(focused()).toBe('Clair');

    key(document.activeElement!, 'Home');
    await settle();
    expect(focused()).toBe('Auto');
    expect(settings.profile.theme).toBe('auto');
    key(document.activeElement!, 'End');
    await settle();
    expect(focused()).toBe('Sombre');
    expect(settings.profile.theme).toBe('dark');
  });

  it('follows a selection changed from outside', async () => {
    settings.profile.theme = 'dark';
    await settle();
    expect(tabStops(group('Apparence'))).toEqual(['Sombre']);
  });
});

describe('Sound feedback radio group (Settings, Voice)', () => {
  it('is a single Tab stop and moves with the arrow keys', async () => {
    const settings = $state(defaultSettings());
    settings.voice.feedback = 'system';
    app = mount(VoiceSection, { target, props: { settings, ensureSaved: async () => {} } });
    await settle();
    const g = group('Retour sonore');
    expect(tabStops(g)).toEqual(['Son système']);

    items(g)[1].focus();
    key(document.activeElement!, 'ArrowRight');
    await settle();
    expect(focused()).toBe('Casque uniquement');
    expect(settings.voice.feedback).toBe('headset');
    expect(tabStops(g)).toEqual(['Casque uniquement']);

    key(document.activeElement!, 'Home');
    await settle();
    expect(focused()).toBe('Aucun');
    expect(settings.voice.feedback).toBe('none');
  });
});

describe('Actions / Decisions tabs', () => {
  beforeEach(async () => {
    app = mount(Actions, { target });
    await settle();
  });

  it('links each tab to the panel it shows', () => {
    const tabs = items(group('Affichage'));
    const panel = target.querySelector<HTMLElement>('[role=tabpanel]')!;
    expect(panel).not.toBeNull();
    for (const tab of tabs) expect(tab.getAttribute('aria-controls')).toBe(panel.id);
    expect(panel.getAttribute('aria-labelledby')).toBe(tabs[0].id);
    expect(tabStops(group('Affichage'))).toEqual(['Actions']);
  });

  it('switches tabs with the arrow keys, Home and End', async () => {
    const g = group('Affichage');
    items(g)[0].focus();
    key(document.activeElement!, 'ArrowRight');
    await settle();
    expect(focused()).toBe('Décisions');
    expect(items(g)[1].getAttribute('aria-selected')).toBe('true');
    expect(tabStops(g)).toEqual(['Décisions']);
    const panel = target.querySelector<HTMLElement>('[role=tabpanel]')!;
    expect(panel.getAttribute('aria-labelledby')).toBe(items(g)[1].id);

    key(document.activeElement!, 'Home');
    await settle();
    expect(focused()).toBe('Actions');
    expect(items(g)[0].getAttribute('aria-selected')).toBe('true');
    key(document.activeElement!, 'End');
    await settle();
    expect(focused()).toBe('Décisions');
  });

  it('leaves Up and Down to the page in a horizontal tab list', async () => {
    const g = group('Affichage');
    items(g)[0].focus();
    key(document.activeElement!, 'ArrowDown');
    await settle();
    expect(focused()).toBe('Actions');
    expect(items(g)[0].getAttribute('aria-selected')).toBe('true');
  });
});
