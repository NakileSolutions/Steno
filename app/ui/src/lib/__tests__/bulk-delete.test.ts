import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { BulkOutcome, MeetingFilter, MeetingSummary, ProjectSummary } from '../types';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import { toasts } from '../ui.svelte';
import Meetings from '../../routes/Meetings.svelte';
import Projects from '../../routes/Projects.svelte';

const mocks = vi.hoisted(() => ({
  listMeetings: vi.fn(),
  previewDeleteMeetings: vi.fn(),
  deleteMeetings: vi.fn(),
  previewDeleteProjects: vi.fn(),
  deleteProjects: vi.fn(),
  listProjects: vi.fn(),
}));
vi.mock('../api', () => ({
  isTauri: false,
  fileBase64: async () => '',
  // Every other call answers nothing: these screens only need the ones above.
  api: new Proxy(
    {},
    { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => (k === 'suggestProjects' ? [] : null)) },
  ),
  onEvent: () => () => {},
}));

const summary = (id: string, title: string, status: MeetingSummary['status'] = 'done'): MeetingSummary => ({
  id, title, title_source: 'user', started_at: '2026-11-24T10:00:00+01:00', ended_at: '2026-11-24T10:45:00+01:00', status,
  confidential: false, agent_provider: null, correlation: 'off', call_app: null, project_id: null,
  correlated: false, open_actions: 0, segment_count: 0, snippet: null,
});
const MEETINGS = [
  summary('synthetic-a', 'Revue Nova'),
  summary('synthetic-b', 'Point Orion'),
  summary('synthetic-live', 'Comité Nova', 'live'),
  summary('synthetic-c', 'Atelier Orion'),
  summary('synthetic-planned', 'Plan Nova', 'planned'),
];
const project = (id: number, name: string): ProjectSummary =>
  ({ id, name, archived: false, meeting_count: 2, open_actions: 0, last_meeting_at: null, next_meeting_at: null }) as ProjectSummary;

let components: ReturnType<typeof mount>[] = [];
let target: HTMLElement;

/** Lets the pending promises (API answers, debounced search) settle, then updates the DOM. */
async function settle(ms = 0) {
  if (ms) await new Promise((r) => setTimeout(r, ms));
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const bar = () => target.querySelector<HTMLElement>('[role="toolbar"]');
const box = (label: string) => target.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`);
const button = (text: string, root: ParentNode = target) => [...root.querySelectorAll('button')].find((b) => b.textContent?.trim() === text);
const dialog = () => target.querySelector<HTMLDialogElement>('dialog[aria-labelledby="bulk-title"]');
const escape = () => window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  location.hash = '#/meetings';
  router.route = { path: '/meetings', parts: ['meetings'], query: {} };
  // jsdom has no modal dialogs.
  HTMLDialogElement.prototype.showModal = function (this: HTMLDialogElement) {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function (this: HTMLDialogElement) {
    this.open = false;
  };
  for (const m of Object.values(mocks)) m.mockReset();
  mocks.listMeetings.mockImplementation(async (f: MeetingFilter) =>
    MEETINGS.filter((m) => !f.query || m.title?.includes(f.query)).map((m) => ({ ...m })),
  );
  mocks.listProjects.mockResolvedValue([]);
  toasts.list = [];
  projects.list = [];
  projects.loaded = true;
});

afterEach(async () => {
  for (const c of components) await unmount(c);
  components = [];
  target.remove();
});

describe('several meetings selected and deleted at once', () => {
  it('selects the rows shown, counts them, and Escape clears the selection', async () => {
    components.push(mount(Meetings, { target }));
    await settle();
    expect(bar()).toBeNull();
    // A planned meeting is not a row of the list: it cannot be checked.
    expect(box('Sélectionner « Plan Nova »')).toBeNull();

    box('Sélectionner « Point Orion »')!.click();
    await settle();
    expect(bar()?.textContent).toContain('1 réunion sélectionnée');

    // Searching: a checked row no longer shown leaves the selection, and the bar with it.
    const search = target.querySelector<HTMLInputElement>('input[data-search]')!;
    search.value = 'Nova';
    search.dispatchEvent(new Event('input', { bubbles: true }));
    await settle(250);
    expect(mocks.listMeetings).toHaveBeenLastCalledWith(expect.objectContaining({ query: 'Nova' }));
    expect(box('Sélectionner « Point Orion »')).toBeNull();
    expect(bar()).toBeNull();

    box('Sélectionner « Revue Nova »')!.click();
    await settle();
    expect(bar()?.textContent).toContain('1 réunion sélectionnée');
    expect(box('Tout sélectionner')!.indeterminate).toBe(true);
    box('Tout sélectionner')!.click();
    await settle();
    expect(bar()?.textContent).toContain('2 réunions sélectionnées');
    expect(box('Sélectionner « Comité Nova »')!.checked).toBe(true);
    expect(box('Tout sélectionner')!.checked).toBe(true);

    escape();
    await settle();
    expect(bar()).toBeNull();
    expect(box('Sélectionner « Revue Nova »')!.checked).toBe(false);
  });

  it('names what is left out before confirming, deletes nothing on Cancel, then only what was listed', async () => {
    mocks.previewDeleteMeetings.mockResolvedValue({
      deleted: ['synthetic-a'],
      skipped: [{ id: 'synthetic-live', title: 'Comité Nova', reason: 'live' }],
    } satisfies BulkOutcome<string>);
    mocks.deleteMeetings.mockResolvedValue({ deleted: ['synthetic-a'], skipped: [] } satisfies BulkOutcome<string>);
    components.push(mount(Meetings, { target }));
    await settle();
    box('Sélectionner « Revue Nova »')!.click();
    box('Sélectionner « Comité Nova »')!.click();
    await settle();
    expect(bar()?.textContent).toContain('2 réunions sélectionnées');

    button('Supprimer…', bar()!)!.click();
    await settle();
    expect(mocks.previewDeleteMeetings).toHaveBeenCalledTimes(1);
    expect([...mocks.previewDeleteMeetings.mock.calls[0][0]].sort()).toEqual(['synthetic-a', 'synthetic-live']);
    const d = dialog()!;
    expect(d.open).toBe(true);
    expect(d.textContent).toContain('Supprimer 1 réunion ?');
    expect(d.textContent).toContain('1 réunion ne sera pas supprimée :');
    const left = d.querySelector('ul[aria-label="Réunions laissées de côté"]')!;
    expect(left.textContent).toContain('Comité Nova');
    expect(left.textContent).toContain('en cours d’écoute');

    // Escape belongs to the window while it is open: the selection stays.
    escape();
    button('Annuler', d)!.click();
    await settle();
    expect(d.open).toBe(false);
    expect(mocks.deleteMeetings).not.toHaveBeenCalled();
    expect(bar()?.textContent).toContain('2 réunions sélectionnées');

    button('Supprimer…', bar()!)!.click();
    await settle();
    button('Supprimer 1 réunion', dialog()!)!.click();
    await settle();
    expect(mocks.deleteMeetings).toHaveBeenCalledTimes(1);
    expect(mocks.deleteMeetings).toHaveBeenCalledWith(['synthetic-a']);
    expect(dialog()!.open).toBe(false);
    expect(toasts.list.map((x) => x.text)).toContain('1 réunion supprimée.');
    expect(bar()).toBeNull();
  });

  it('cannot confirm when nothing can be deleted', async () => {
    mocks.previewDeleteMeetings.mockResolvedValue({
      deleted: [],
      skipped: [{ id: 'synthetic-live', title: 'Comité Nova', reason: 'live' }],
    } satisfies BulkOutcome<string>);
    components.push(mount(Meetings, { target }));
    await settle();
    box('Sélectionner « Comité Nova »')!.click();
    await settle();
    button('Supprimer…', bar()!)!.click();
    await settle();
    expect(dialog()!.textContent).toContain('Aucune des réunions sélectionnées ne peut être supprimée.');
    expect(dialog()!.querySelector<HTMLButtonElement>('button[type="submit"]')!.disabled).toBe(true);
  });
});

describe('several projects selected and deleted at once', () => {
  it('asks whether their meetings are detached or deleted (then typed: how many), and sends that choice', async () => {
    router.route = { path: '/projects', parts: ['projects'], query: {} };
    projects.list = [project(1, 'Nova'), project(2, 'Orion'), project(3, 'Lyra')];
    mocks.listProjects.mockResolvedValue([project(1, 'Nova'), project(3, 'Lyra')]);
    mocks.previewDeleteProjects.mockImplementation(async (ids: number[], withMeetings: boolean) =>
      withMeetings
        ? { deleted: [2], skipped: [{ id: 1, title: 'Nova', reason: 'live' }], meetings: 2 }
        : { deleted: ids, skipped: [], meetings: 4 },
    );
    mocks.deleteProjects.mockResolvedValue({ deleted: [2], skipped: [], meetings: 2 } satisfies BulkOutcome<number>);
    components.push(mount(Projects, { target }));
    await settle();
    box('Sélectionner « Nova »')!.click();
    box('Sélectionner « Orion »')!.click();
    await settle();
    expect(bar()?.textContent).toContain('2 projets sélectionnés');

    button('Supprimer…', bar()!)!.click();
    await settle();
    expect(mocks.previewDeleteProjects).toHaveBeenLastCalledWith([1, 2], false);
    const d = dialog()!;
    expect(d.textContent).toContain('Supprimer 2 projets ?');
    expect(d.textContent).toContain('Leurs 4 réunions restent dans Sténo, sans projet.');
    // Only detached: nothing to type, the confirmation is enabled.
    const typedBox = () => d.querySelector<HTMLInputElement>('input.input');
    expect(typedBox()).toBeNull();
    expect(d.textContent).not.toContain('pour confirmer');
    expect(button('Supprimer 2 projets', d)!.disabled).toBe(false);

    const deleteToo = [...d.querySelectorAll('label')].find((l) => l.textContent?.includes('Les supprimer aussi'))!;
    deleteToo.querySelector('input')!.click();
    await settle();
    expect(mocks.previewDeleteProjects).toHaveBeenLastCalledWith([1, 2], true);
    expect(d.textContent).toContain('Supprimer 1 projet ?');
    expect(d.textContent).toContain('Leurs 2 réunions (transcriptions, comptes rendus, notes) seront supprimées définitivement.');
    expect(d.textContent).toContain('1 projet ne sera pas supprimé :');
    const left = d.querySelector('ul[aria-label="Projets laissés de côté"]')!;
    expect(left.textContent).toContain('Nova');
    expect(left.textContent).toContain('une de ses réunions est en cours d’écoute');

    // Their meetings deleted too: the number of meetings deleted is typed first, as a project's
    // name is for one project.
    const confirm = button('Supprimer 1 projet et ses réunions', d)!;
    const type = async (value: string) => {
      typedBox()!.value = value;
      typedBox()!.dispatchEvent(new Event('input', { bubbles: true }));
      await settle();
    };
    expect(d.textContent).toContain('Tapez 2 pour confirmer :');
    expect(confirm.disabled).toBe(true);
    await type('3');
    expect(confirm.disabled).toBe(true);
    d.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
    await settle();
    expect(mocks.deleteProjects).not.toHaveBeenCalled();
    await type(' 2 ');
    expect(confirm.disabled).toBe(false);

    // Back to detaching: the typed safeguard goes; again to deleting: it is asked again.
    [...d.querySelectorAll('label')].find((l) => l.textContent?.includes('Les garder dans Sténo'))!.querySelector('input')!.click();
    await settle();
    expect(typedBox()).toBeNull();
    deleteToo.querySelector('input')!.click();
    await settle();
    expect(typedBox()!.value).toBe('');
    expect(button('Supprimer 1 projet et ses réunions', d)!.disabled).toBe(true);
    await type('2');

    button('Supprimer 1 projet et ses réunions', d)!.click();
    await settle();
    expect(mocks.deleteProjects).toHaveBeenCalledTimes(1);
    expect(mocks.deleteProjects).toHaveBeenCalledWith([2], true);
    expect(toasts.list.map((x) => x.text)).toContain('1 projet supprimé.');
    expect(mocks.listProjects).toHaveBeenCalled();
    expect(bar()).toBeNull();
  });
});
