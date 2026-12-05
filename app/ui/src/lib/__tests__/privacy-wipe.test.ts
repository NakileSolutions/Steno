import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { defaultSettings } from '../mock-data';
import { markOpened, opened } from '../opened.svelte';
import PrivacySection from '../../routes/settings/PrivacySection.svelte';

// Settings → Privacy → "Tout supprimer" also forgets the meetings remembered for the palette
// (#427): their ids hold the date and the title of meetings that are gone.

const mocks = vi.hoisted(() => ({ deleteAllData: vi.fn(async () => null) }));
vi.mock('../api', () => ({
  isTauri: false,
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onEvent: () => () => {},
  onResync: () => () => {},
  openExternal: () => {},
}));
vi.mock('../ui.svelte', async (orig) => ({ ...(await orig<typeof import('../ui.svelte')>()), confirmDialog: async () => true }));

let component: ReturnType<typeof mount> | undefined;
afterEach(() => {
  if (component) unmount(component);
  component = undefined;
  document.body.innerHTML = '';
});

describe('Delete all data', () => {
  it('forgets the meetings remembered for the palette', async () => {
    markOpened('2026-11-27-1630-entretien-annuel');
    expect(localStorage.getItem('steno.palette.recent')).toContain('entretien-annuel');

    component = mount(PrivacySection, { target: document.body, props: { settings: defaultSettings() } });
    flushSync();
    const wipe = [...document.querySelectorAll('button')].find((b) => b.textContent?.includes('Tout supprimer'));
    wipe?.click();

    await vi.waitFor(() => expect(mocks.deleteAllData).toHaveBeenCalled());
    await vi.waitFor(() => expect(opened.ids).toEqual([]));
    expect(localStorage.getItem('steno.palette.recent')).toBeNull();
  });
});
