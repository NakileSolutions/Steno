import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { MeetingSummary } from '../types';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import { i18n } from '../i18n.svelte';
import Meetings from '../../routes/Meetings.svelte';

const mocks = vi.hoisted(() => ({ listMeetings: vi.fn(), listProjects: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  fileBase64: async () => '',
  // Every other call answers nothing: the list only needs the ones above.
  api: new Proxy(
    {},
    { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => (k === 'suggestProjects' ? [] : null)) },
  ),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const summary = (id: string, title: string, status: MeetingSummary['status']): MeetingSummary => ({
  id, title, title_source: 'user', started_at: '2026-11-24T10:00:00+01:00', ended_at: '2026-11-24T10:45:00+01:00', status,
  confidential: false, agent_provider: null, correlation: 'off', call_app: null, project_id: null,
  correlated: false, open_actions: 0, segment_count: 0, snippet: null,
});

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

/** The row of the list whose link holds `title`. */
const row = (title: string) =>
  [...target.querySelectorAll<HTMLAnchorElement>('a.mitem')].find((a) => a.querySelector('.title')?.textContent === title);

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  location.hash = '#/meetings';
  router.route = { path: '/meetings', parts: ['meetings'], query: {} };
  mocks.listMeetings.mockReset();
  mocks.listMeetings.mockResolvedValue([
    summary('synthetic-failed', 'Revue Nova', 'error'),
    summary('synthetic-ok', 'Point Orion', 'done'),
    summary('synthetic-busy', 'Atelier Orion', 'processing'),
  ]);
  mocks.listProjects.mockResolvedValue([]);
  projects.list = [];
  projects.loaded = true;
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
  i18n.lang = 'fr';
});

describe('a meeting whose summary failed, in the Meetings list', () => {
  it('carries an “Erreur” pill that says why, and only that row', async () => {
    component = mount(Meetings, { target });
    await settle();

    const mark = row('Revue Nova')?.querySelector<HTMLElement>('.pill.err');
    expect(mark?.textContent?.trim()).toBe('Erreur');
    expect(mark?.title).toBe('Le compte rendu n’a pas pu être rédigé');

    expect(row('Point Orion')?.querySelector('.pill.err')).toBeNull();
    expect(row('Atelier Orion')?.querySelector('.pill.err')).toBeNull();
    expect(row('Atelier Orion')?.textContent).toContain('Traitement…');
  });

  it('is translated in English', async () => {
    i18n.lang = 'en';
    component = mount(Meetings, { target });
    await settle();

    const mark = row('Revue Nova')?.querySelector<HTMLElement>('.pill.err');
    expect(mark?.textContent?.trim()).toBe('Error');
    expect(mark?.title).toBe('The summary could not be written');
  });
});
