import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ArchiveImportOutcome, ArchivePreview, MeetingFilter, MeetingSummary, ProjectSummary, SelectionShare, SharePreview } from '../types';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import { ApiError } from '../errors';
import { cancelPassword, closeImport, openStenoBlob, stenoFiles } from '../stenoFiles.svelte';
import { toasts } from '../ui.svelte';
import Meetings from '../../routes/Meetings.svelte';
import Projects from '../../routes/Projects.svelte';
import ShareDialog from '../components/ShareDialog.svelte';
import ArchiveImportDialog from '../components/ArchiveImportDialog.svelte';
import PasswordDialog from '../components/PasswordDialog.svelte';

const env = vi.hoisted(() => ({ tauri: true }));
const mocks = vi.hoisted(() => ({
  listMeetings: vi.fn(),
  listProjects: vi.fn(),
  previewShareSelection: vi.fn(),
  saveSelectionArchive: vi.fn(),
  exportSelectionArchive: vi.fn(),
  inspectArchive: vi.fn(),
  importArchive: vi.fn(),
}));
vi.mock('../api', () => ({
  get isTauri() {
    return env.tauri;
  },
  fileBase64: async (b: Blob) => btoa(await b.text()),
  // Every other call answers nothing: these screens only need the ones above.
  api: new Proxy(
    {},
    { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => (k === 'suggestProjects' ? [] : null)) },
  ),
  onEvent: () => () => {},
}));

const summary = (id: string, title: string): MeetingSummary => ({
  id, title, title_source: 'user', started_at: '2026-11-24T10:00:00+01:00', ended_at: '2026-11-24T10:45:00+01:00', status: 'done',
  confidential: false, agent_provider: null, correlation: 'off', call_app: null, project_id: null,
  correlated: false, open_actions: 0, segment_count: 0, snippet: null,
});
const MEETINGS = [summary('synthetic-a', 'Revue Nova'), summary('synthetic-b', 'Point Orion'), summary('synthetic-c', 'Budget Lyra')];
const project = (id: number, name: string, archived = false): ProjectSummary =>
  ({ id, name, archived, meeting_count: 2, open_actions: 0, last_meeting_at: null, next_meeting_at: null }) as ProjectSummary;

const meetingPreview = (n: number, extra: Partial<SharePreview['meetings'][number]> = {}): SharePreview => ({
  kind: 'meeting', sender: 'Camille Durand', exported_at: '2026-11-25T08:30:00Z', transcript: true,
  meetings: [{
    share_id: `c0ffee00-0000-4000-8000-00000000000${n}`, title: `Synthetic review ${n}`, started_at: `2026-11-2${n}T10:00:00+01:00`,
    ended_at: null, segments: 3, decisions: 1, actions: 1, refs: 0, existing: null, ...extra,
  }],
  existing: extra.existing ?? null, project: null, merge_candidates: [],
});
const projectPreview: SharePreview = {
  kind: 'project', sender: 'Camille Durand', exported_at: '2026-11-25T08:30:00Z', transcript: false,
  meetings: [meetingPreview(4).meetings[0], meetingPreview(5).meetings[0]], existing: null,
  project: { share_id: 'c0ffee00-0000-4000-8000-0000000000aa', name: 'Synthetic Nova', existing: { project_id: 9, name: 'Synthetic Nova', archived: false } },
  merge_candidates: [],
};

let components: ReturnType<typeof mount>[] = [];
let target: HTMLElement;

function keep(component: ReturnType<typeof mount>) {
  components.push(component);
  flushSync();
}

/** Lets the pending promises (file read, API answers) settle, then updates the DOM. */
async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const bar = () => target.querySelector<HTMLElement>('[role="toolbar"]');
const box = (label: string) => target.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`)!;
const button = (text: string, root: ParentNode = target) => [...root.querySelectorAll('button')].find((b) => b.textContent?.trim() === text);
const shareDialog = () => target.querySelector<HTMLDialogElement>('dialog[aria-labelledby="share-title"]')!;
const archiveDialog = () => target.querySelector<HTMLDialogElement>('dialog[aria-labelledby="archive-import-title"]')!;
const checkbox = (label: string, root: ParentNode = target) =>
  [...root.querySelectorAll<HTMLLabelElement>('label.check')].find((l) => l.textContent?.includes(label))?.querySelector('input') as HTMLInputElement;

beforeEach(() => {
  env.tauri = true;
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
  mocks.listMeetings.mockImplementation(async (f: MeetingFilter) => MEETINGS.filter((m) => !f.query || m.title?.includes(f.query)).map((m) => ({ ...m })));
  mocks.listProjects.mockResolvedValue([project(3, 'Catalogue'), project(4, 'Archived project', true)]);
  stenoFiles.share = null;
  stenoFiles.shareProject = null;
  stenoFiles.shareSelection = null;
  stenoFiles.pendingArchive = null;
  stenoFiles.locked = null;
  toasts.list = [];
  projects.list = [];
  projects.loaded = true;
});

afterEach(async () => {
  for (const c of components) await unmount(c);
  components = [];
  cancelPassword();
  closeImport();
  target.remove();
});

describe('sharing the meetings or projects checked in a list', () => {
  it('opens one share window for the meetings checked, names what is left out, then saves one archive', async () => {
    let answer: (v: SelectionShare) => void = () => {};
    mocks.previewShareSelection.mockReturnValue(new Promise((r) => (answer = r)));
    mocks.saveSelectionArchive.mockResolvedValue({
      path: '/synthetic/Downloads/steno-reunions-2026-11-25.zip', files: 1,
      left_out: [
        { id: 'synthetic-c', title: 'Budget Lyra', reason: 'confidential' },
        { id: 'synthetic-b', title: 'Point Orion', reason: 'live' },
      ],
      meetings_left_out: [],
    });
    keep(mount(Meetings, { target }));
    keep(mount(ShareDialog, { target }));
    await settle();
    box('Sélectionner « Revue Nova »').click();
    box('Sélectionner « Budget Lyra »').click();
    await settle();
    expect(bar()?.textContent).toContain('2 réunions sélectionnées');

    button('Partager…', bar()!)!.click();
    await settle();
    expect(mocks.previewShareSelection).toHaveBeenCalledTimes(1);
    expect(mocks.previewShareSelection.mock.calls[0][0]).toEqual({ meetingIds: ['synthetic-a', 'synthetic-c'] });
    const d = shareDialog();
    expect(d.open).toBe(true);
    expect(d.querySelector('h2')?.textContent).toBe('Partager 2 réunions');
    expect(d.textContent).toContain('tous vont dans une archive .zip');
    // Until the core says what is left out, nothing can be written.
    expect(button('Enregistrer…', d)!.disabled).toBe(true);
    answer({ files: 1, left_out: [{ id: 'synthetic-c', title: null, reason: 'confidential' }], meetings_left_out: [] });
    await settle();
    expect(d.textContent).toContain('1 fichier dans l’archive');
    expect(d.textContent).toContain('1 élément laissé de côté :');
    const left = d.querySelector('[aria-label="Éléments laissés de côté"]')!;
    // Without a title from the core, the name the list showed.
    expect(left.textContent).toContain('Budget Lyra');
    expect(left.textContent).toContain('confidentielle');

    // Cancel: nothing written, the selection stays.
    button('Annuler', d)!.click();
    await settle();
    expect(d.open).toBe(false);
    expect(mocks.saveSelectionArchive).not.toHaveBeenCalled();
    expect(bar()?.textContent).toContain('2 réunions sélectionnées');

    mocks.previewShareSelection.mockResolvedValue({ files: 1, left_out: [{ id: 'synthetic-c', title: 'Budget Lyra', reason: 'confidential' }], meetings_left_out: [] });
    button('Partager…', bar()!)!.click();
    await settle();
    checkbox('Inclure les transcriptions', d).click();
    checkbox('Protéger par un mot de passe', d).click();
    flushSync();
    expect(d.textContent).toContain('Il protège chaque fichier de l’archive.');
    const [pw, confirm] = [...d.querySelectorAll<HTMLInputElement>('input[type=password]')];
    for (const field of [pw, confirm]) {
      field.value = 'synthétique-42';
      field.dispatchEvent(new Event('input'));
    }
    flushSync();
    button('Enregistrer…', d)!.click();
    await settle();
    expect(mocks.saveSelectionArchive).toHaveBeenCalledWith({ meetingIds: ['synthetic-a', 'synthetic-c'] }, true, 'synthétique-42');
    expect(d.open).toBe(false);
    const said = toasts.list.map((x) => x.text);
    expect(said).toContain('Archive enregistrée : steno-reunions-2026-11-25.zip');
    // Left out while the archive was written, not in the window: named too.
    expect(said).toContain('Laissé de côté pendant l’écriture : Point Orion');
    expect(said.some((x) => x.includes('Budget Lyra'))).toBe(false);
  });

  it('cannot save when nothing can be shared, and downloads the archive outside the app', async () => {
    env.tauri = false;
    mocks.previewShareSelection.mockResolvedValue({ files: 0, left_out: [{ id: 'synthetic-a', title: 'Revue Nova', reason: 'planned' }], meetings_left_out: [] });
    keep(mount(Meetings, { target }));
    keep(mount(ShareDialog, { target }));
    await settle();
    box('Sélectionner « Revue Nova »').click();
    await settle();
    button('Partager…', bar()!)!.click();
    await settle();
    const d = shareDialog();
    expect(d.textContent).toContain('Rien à partager : aucun des éléments sélectionnés ne peut être partagé.');
    expect(d.textContent).toContain('prévue, pas encore eu lieu');
    expect(button('Télécharger', d)!.disabled).toBe(true);
    d.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
    await settle();
    expect(mocks.exportSelectionArchive).not.toHaveBeenCalled();
    button('Annuler', d)!.click();
    await settle();

    mocks.previewShareSelection.mockResolvedValue({ files: 1, left_out: [], meetings_left_out: [] });
    mocks.exportSelectionArchive.mockResolvedValue({ data: btoa('PK synthetic archive'), name: 'steno-reunions-2026-11-25.zip', files: 1, left_out: [], meetings_left_out: [] });
    const created = vi.fn((_: Blob) => 'blob:synthetic');
    const original = { create: URL.createObjectURL, revoke: URL.revokeObjectURL };
    Object.assign(URL, { createObjectURL: created, revokeObjectURL: () => {} });
    const downloads: string[] = [];
    const click = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (this: HTMLAnchorElement) {
      downloads.push(this.download);
    });
    try {
      button('Partager…', bar()!)!.click();
      await settle();
      button('Télécharger', d)!.click();
      await settle();
      expect(mocks.exportSelectionArchive).toHaveBeenCalledWith({ meetingIds: ['synthetic-a'] }, false);
      expect(downloads).toEqual(['steno-reunions-2026-11-25.zip']);
      expect(await created.mock.calls[0][0].text()).toBe('PK synthetic archive');
    } finally {
      click.mockRestore();
      Object.assign(URL, { createObjectURL: original.create, revokeObjectURL: original.revoke });
    }
  });

  it('shares the projects checked, naming the projects and the meetings left out', async () => {
    router.route = { path: '/projects', parts: ['projects'], query: {} };
    projects.list = [project(1, 'Nova'), project(2, 'Orion'), project(5, 'Secret')];
    mocks.listProjects.mockResolvedValue(projects.list);
    mocks.previewShareSelection.mockResolvedValue({
      files: 2,
      left_out: [{ id: 5, title: 'Secret', reason: 'confidential' }],
      meetings_left_out: [{ meeting_id: 'm-secret', title: 'Synthetic budget', started_at: '2026-11-27T09:00:00+01:00', reason: 'confidential' }],
    } satisfies SelectionShare);
    mocks.saveSelectionArchive.mockResolvedValue(null);
    keep(mount(Projects, { target }));
    keep(mount(ShareDialog, { target }));
    await settle();
    for (const name of ['Nova', 'Orion', 'Secret']) box(`Sélectionner « ${name} »`).click();
    await settle();
    button('Partager…', bar()!)!.click();
    await settle();
    expect(mocks.previewShareSelection).toHaveBeenCalledWith({ projectIds: [1, 2, 5] });
    const d = shareDialog();
    expect(d.querySelector('h2')?.textContent).toBe('Partager 3 projets');
    expect(d.textContent).toContain('Chaque projet devient un fichier Sténo');
    expect(d.querySelector('[aria-label="Éléments laissés de côté"]')?.textContent).toContain('Secret — confidentiel');
    const meetingsLeft = d.querySelector('[aria-label="Réunions laissées de côté"]')!;
    expect(meetingsLeft.textContent).toContain('1 réunion de ces projets laissée de côté :');
    expect(meetingsLeft.textContent).toContain('Synthetic budget');
    // Cancelled in the save window: no message.
    button('Enregistrer…', d)!.click();
    await settle();
    expect(mocks.saveSelectionArchive).toHaveBeenCalledWith({ projectIds: [1, 2, 5] }, false);
    expect(toasts.list).toEqual([]);
  });
});

describe('opening an archive of Sténo files', () => {
  const archive: ArchivePreview = {
    files: [
      { name: 'a.steno', preview: meetingPreview(1), error: null },
      { name: 'b.steno', preview: meetingPreview(2, { existing: { meeting_id: 'mine', newer: false, from: null, merged: false } }), error: null },
      { name: 'c.steno', preview: meetingPreview(3, { existing: { meeting_id: 'older', newer: true, from: 'Inès', merged: false } }), error: null },
      { name: 'nova.steno', preview: projectPreview, error: null },
      { name: 'broken.steno', preview: null, error: 'Ce fichier n’est pas un fichier Sténo.' },
    ],
  };
  const outcome: ArchiveImportOutcome = {
    files: [
      { name: 'a.steno', meeting: { meeting_id: 'new-1', status: 'created' }, project: null, error: null },
      { name: 'b.steno', meeting: { meeting_id: 'mine', status: 'existing' }, project: null, error: null },
      { name: 'c.steno', meeting: { meeting_id: 'older', status: 'updated' }, project: null, error: null },
      {
        name: 'nova.steno', meeting: null, error: null,
        project: { project_id: 9, project_created: false, meetings: [{ meeting_id: 'new-4', status: 'created' }, { meeting_id: 'new-5', status: 'created' }] },
      },
      { name: 'broken.steno', meeting: null, project: null, error: 'Ce fichier n’est pas un fichier Sténo.' },
    ],
  };

  it('lists every file it holds, those already here marked, and imports them in one click', async () => {
    mocks.inspectArchive.mockResolvedValue(archive);
    mocks.importArchive.mockResolvedValue(outcome);
    keep(mount(ArchiveImportDialog, { target }));
    void openStenoBlob(new File(['synthetic archive'], 'reunions.ZIP'));
    await settle();
    expect(mocks.inspectArchive).toHaveBeenCalledWith(btoa('synthetic archive'));
    const d = archiveDialog();
    expect(d.open).toBe(true);
    expect(d.querySelector('h2')?.textContent).toBe('Importer une archive');
    const text = d.textContent ?? '';
    for (const fact of [
      '5 fichiers Sténo', '1 illisible', 'Transcriptions incluses', 'Envoyée par Camille Durand', 'Nom saisi par l’expéditeur, non vérifié.',
      'Synthetic review 1', 'Synthetic Nova', '2 réunions', 'broken.steno', 'Ce fichier n’est pas un fichier Sténo.',
      'Chaque projet devient un nouveau projet, ou rejoint celui déjà importé',
    ]) {
      expect(text).toContain(fact);
    }
    const tags = [...d.querySelectorAll('.tag')].map((x) => x.textContent);
    expect(tags).toEqual(['déjà présente', 'version plus récente', 'projet déjà importé']);
    expect(mocks.importArchive).not.toHaveBeenCalled();
    // One project for all the meetings (none by default, archived ones not offered), not confidential, no update.
    const select = d.querySelector<HTMLSelectElement>('select[aria-label="Projet des réunions importées"]')!;
    expect(select.value).toBe('');
    expect([...select.options].map((o) => o.textContent)).toEqual(['Sans projet', 'Catalogue']);
    expect(checkbox('Confidentiel', d).checked).toBe(false);
    const update = checkbox('Mettre à jour la réunion déjà importée', d);
    expect(update.checked).toBe(false);
    expect(text).not.toContain('Fusionner');

    select.value = '3';
    select.dispatchEvent(new Event('change'));
    update.click();
    flushSync();
    button('Importer', d)!.click();
    await settle();
    expect(mocks.importArchive).toHaveBeenCalledWith(btoa('synthetic archive'), { projectId: 3, confidential: false, update: true });
    expect(d.open).toBe(false);
    expect(stenoFiles.pendingArchive).toBeNull();
    expect(router.route.path).toBe('/meetings');
    const said = toasts.list.map((x) => x.text);
    expect(said).toContain('Archive importée : 3 réunions importées, 1 déjà présente, 1 mise à jour.');
    expect(said).toContain('Non importé : broken.steno (Ce fichier n’est pas un fichier Sténo.)');
  });

  it('asks for the password of a protected archive, then imports with it; refuses a too large one before reading it', async () => {
    const PASSWORD = 'synthétique-42';
    mocks.inspectArchive.mockImplementation(async (_data: string, password?: string) => {
      if (password === undefined) throw new ApiError('Ce fichier Sténo est protégé par un mot de passe.', 'password_required');
      if (password !== PASSWORD) throw new ApiError('Mot de passe incorrect ou fichier endommagé.');
      return { files: [archive.files[0]] };
    });
    mocks.importArchive.mockResolvedValue({ files: [outcome.files[0]] });
    keep(mount(PasswordDialog, { target }));
    keep(mount(ArchiveImportDialog, { target }));
    void openStenoBlob(new File(['locked archive'], 'protege.zip'));
    await settle();
    const prompt = target.querySelector<HTMLDialogElement>('dialog[aria-labelledby=password-title]')!;
    expect(prompt.open).toBe(true);
    expect(stenoFiles.pendingArchive).toBeNull();
    const field = prompt.querySelector<HTMLInputElement>('input[type=password]')!;
    field.value = PASSWORD;
    field.dispatchEvent(new Event('input'));
    flushSync();
    button('Ouvrir', prompt)!.click();
    await settle();
    expect(prompt.open).toBe(false);
    expect(archiveDialog().open).toBe(true);
    button('Importer', archiveDialog())!.click();
    await settle();
    expect(mocks.importArchive).toHaveBeenCalledWith(btoa('locked archive'), { projectId: null, confidential: false, update: false, password: PASSWORD });
    expect(toasts.list.map((x) => x.text)).toContain('Archive importée : 1 réunion importée.');

    // Over 32 MB: refused before it is read, nothing asked of the core.
    mocks.inspectArchive.mockReset();
    const big = new File(['x'], 'big.zip');
    Object.defineProperty(big, 'size', { value: 32 * 1024 * 1024 + 1 });
    await openStenoBlob(big);
    await settle();
    expect(mocks.inspectArchive).not.toHaveBeenCalled();
    expect(toasts.list.map((x) => x.text)).toContain('Archive trop volumineuse (plus de 32 Mo).');
  });
});
