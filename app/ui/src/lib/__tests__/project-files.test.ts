import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ProjectSummary, SharePreview, SharedMeetingPreview } from '../types';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import { cancelPassword, closeImport, openStenoBlob, projectFileName, projectShareItem, stenoFiles } from '../stenoFiles.svelte';
import { toasts } from '../ui.svelte';
import Menu from '../components/Menu.svelte';
import ShareDialog from '../components/ShareDialog.svelte';
import ImportDialog from '../components/ImportDialog.svelte';
import ProjectImportDialog from '../components/ProjectImportDialog.svelte';

const env = vi.hoisted(() => ({ tauri: true }));
const mocks = vi.hoisted(() => ({
  previewProjectFile: vi.fn(),
  exportProjectFile: vi.fn(),
  saveProjectFile: vi.fn(),
  importProjectFile: vi.fn(),
  importMeetingFile: vi.fn(),
  inspectMeetingFile: vi.fn(),
  listProjects: vi.fn(),
}));
vi.mock('../api', () => ({
  get isTauri() {
    return env.tauri;
  },
  fileBase64: async (b: Blob) => btoa(await b.text()),
  api: {
    previewProjectFile: (...a: unknown[]) => mocks.previewProjectFile(...a),
    exportProjectFile: (...a: unknown[]) => mocks.exportProjectFile(...a),
    saveProjectFile: (...a: unknown[]) => mocks.saveProjectFile(...a),
    importProjectFile: (...a: unknown[]) => mocks.importProjectFile(...a),
    importMeetingFile: (...a: unknown[]) => mocks.importMeetingFile(...a),
    inspectMeetingFile: (...a: unknown[]) => mocks.inspectMeetingFile(...a),
    listProjects: (...a: unknown[]) => mocks.listProjects(...a),
  },
  onEvent: () => () => {},
}));

const nova = { id: 7, name: 'Synthetic Nova', confidential: false };

const meeting = (n: number, extra: Partial<SharedMeetingPreview> = {}): SharedMeetingPreview => ({
  share_id: `c0ffee00-0000-4000-8000-00000000000${n}`, title: `Synthetic review ${n}`, started_at: `2026-11-2${n}T10:00:00+01:00`,
  ended_at: null, segments: 0, decisions: 1, actions: 2, refs: 0, existing: null, ...extra,
});

const projectPreview = (extra: Partial<SharePreview> = {}): SharePreview => ({
  kind: 'project', sender: 'Camille Durand', exported_at: '2026-11-25T08:30:00Z', transcript: false,
  meetings: [meeting(1), meeting(2), meeting(3)], existing: null,
  project: { share_id: 'c0ffee00-0000-4000-8000-0000000000aa', name: 'Synthetic Nova', existing: null },
  ...extra,
});

const project = (id: number, name: string, archived = false) => ({ id, name, archived }) as ProjectSummary;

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

const button = (text: string) => [...target.querySelectorAll('button')].find((b) => b.textContent?.trim() === text);
const radio = (value: string) => target.querySelector<HTMLInputElement>(`input[type=radio][value=${value}]`)!;
const checkbox = (label: string) =>
  [...target.querySelectorAll<HTMLLabelElement>('label.check')].find((l) => l.textContent?.includes(label))?.querySelector('input') as HTMLInputElement;

beforeEach(() => {
  env.tauri = true;
  target = document.createElement('div');
  document.body.appendChild(target);
  location.hash = '#/projects';
  router.route = { path: '/projects', parts: ['projects'], query: {} };
  // jsdom has no modal dialogs.
  HTMLDialogElement.prototype.showModal = function (this: HTMLDialogElement) {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function (this: HTMLDialogElement) {
    this.open = false;
  };
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
  for (const m of Object.values(mocks)) m.mockReset();
  mocks.listProjects.mockResolvedValue([project(3, 'Catalogue'), project(4, 'Archived project', true), project(9, 'Synthetic Nova (imported)')]);
  mocks.importProjectFile.mockResolvedValue({
    project_id: 12, project_created: true,
    meetings: [{ meeting_id: 'm1', status: 'created' }, { meeting_id: 'm2', status: 'created' }, { meeting_id: 'm3', status: 'existing' }],
  });
  stenoFiles.share = null;
  stenoFiles.shareProject = null;
  stenoFiles.pending = null;
  stenoFiles.pendingProject = null;
  stenoFiles.update = null;
  stenoFiles.locked = null;
  projects.list = [];
  toasts.list = [];
});

afterEach(async () => {
  for (const c of components) await unmount(c);
  components = [];
  cancelPassword();
  closeImport();
  target.remove();
  vi.unstubAllGlobals();
});

describe('sharing a project as a .steno file', () => {
  it('is unavailable, with the reason, for a confidential project', () => {
    keep(mount(Menu, { target, props: { icon: 'dots', title: 'Actions du projet', items: [projectShareItem({ ...nova, confidential: true })] } }));
    target.querySelector<HTMLButtonElement>('button[aria-haspopup]')!.click();
    flushSync();
    const entry = target.querySelector<HTMLButtonElement>('[role=menuitem]')!;
    expect(entry.textContent).toContain('Partager le projet (fichier Sténo)…');
    expect(entry.disabled).toBe(true);
    expect(entry.title).toBe('Projet confidentiel : partage impossible.');
    entry.click();
    expect(stenoFiles.shareProject).toBeNull();
  });

  it('names the meetings left out before writing, then opens the save window (app)', async () => {
    let answer: (v: unknown) => void = () => {};
    mocks.previewProjectFile.mockReturnValue(new Promise((r) => (answer = r)));
    mocks.saveProjectFile.mockResolvedValue('/synthetic/Downloads/synthetic-nova.steno');
    keep(mount(ShareDialog, { target }));
    projectShareItem(nova).action();
    flushSync();
    expect(stenoFiles.shareProject?.id).toBe(7);
    expect(target.querySelector('h2')?.textContent).toBe('Partager le projet en fichier Sténo');
    expect(mocks.previewProjectFile).toHaveBeenCalledWith(7);
    // Until the core says what is left out, nothing can be written.
    expect(button('Enregistrer…')!.disabled).toBe(true);
    answer({
      meetings: 2,
      left_out: [
        { meeting_id: 'secret', title: 'Synthetic budget', started_at: '2026-11-27T09:00:00+01:00', reason: 'confidential' },
        { meeting_id: 'live', title: 'Synthetic stand-up', started_at: '2026-11-28T09:00:00+01:00', reason: 'live' },
      ],
    });
    await settle();
    const text = target.textContent ?? '';
    for (const fact of ['2 réunions dans le fichier', '2 réunions laissées de côté :', 'Synthetic budget', 'confidentielle', 'Synthetic stand-up', 'en cours d’écoute', 'ni dépôts, ni connecteurs, ni documents']) {
      expect(text).toContain(fact);
    }
    expect(mocks.saveProjectFile).not.toHaveBeenCalled();
    const transcripts = checkbox('Inclure les transcriptions');
    expect(transcripts.checked).toBe(false);
    transcripts.click();
    flushSync();
    button('Enregistrer…')!.click();
    await settle();
    expect(mocks.saveProjectFile).toHaveBeenCalledWith(7, true);
    expect(stenoFiles.shareProject).toBeNull();
    expect(toasts.list.map((x) => x.text)).toContain('Fichier Sténo enregistré : synthetic-nova.steno');
    expect(mocks.exportProjectFile).not.toHaveBeenCalled();
  });

  it('says when the file will hold the template only, and sends a password only when asked', async () => {
    mocks.previewProjectFile.mockResolvedValue({ meetings: 0, left_out: [] });
    mocks.saveProjectFile.mockResolvedValue(null);
    keep(mount(ShareDialog, { target }));
    stenoFiles.shareProject = nova;
    flushSync();
    await settle();
    expect(target.textContent).toContain('Aucune réunion à partager : le fichier ne contiendra que le modèle du projet.');
    expect(target.textContent).not.toContain('laissée');
    checkbox('Protéger par un mot de passe').click();
    flushSync();
    const [pw, confirm] = [...target.querySelectorAll<HTMLInputElement>('input[type=password]')];
    pw.value = 'synthétique-42';
    pw.dispatchEvent(new Event('input'));
    confirm.value = 'synthétique-42';
    confirm.dispatchEvent(new Event('input'));
    flushSync();
    button('Enregistrer…')!.click();
    await settle();
    expect(mocks.saveProjectFile).toHaveBeenCalledWith(7, false, 'synthétique-42');
  });

  it('shows the core’s refusal and writes nothing', async () => {
    mocks.previewProjectFile.mockRejectedValue(new Error('projet confidentiel : partage impossible'));
    keep(mount(ShareDialog, { target }));
    stenoFiles.shareProject = nova;
    flushSync();
    await settle();
    expect(target.querySelector('[role=alert]')?.textContent).toBe('projet confidentiel : partage impossible');
    expect(button('Enregistrer…')!.disabled).toBe(true);
    expect(mocks.saveProjectFile).not.toHaveBeenCalled();
  });

  it('downloads the file outside the app, named as the core names it', async () => {
    env.tauri = false;
    mocks.previewProjectFile.mockResolvedValue({ meetings: 1, left_out: [] });
    mocks.exportProjectFile.mockResolvedValue({ data: btoa('PK synthetic'), left_out: [] });
    const created = vi.fn((_: Blob) => 'blob:synthetic');
    const original = { create: URL.createObjectURL, revoke: URL.revokeObjectURL };
    Object.assign(URL, { createObjectURL: created, revokeObjectURL: () => {} });
    const downloads: string[] = [];
    const click = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (this: HTMLAnchorElement) {
      downloads.push(this.download);
    });
    try {
      keep(mount(ShareDialog, { target }));
      stenoFiles.shareProject = { id: 7, name: 'Révision « Été » 2026', confidential: false };
      flushSync();
      await settle();
      button('Télécharger')!.click();
      await settle();
      expect(mocks.exportProjectFile).toHaveBeenCalledWith(7, false);
      expect(downloads).toEqual(['revision-ete-2026.steno']);
      expect(await created.mock.calls[0][0].text()).toBe('PK synthetic');
    } finally {
      click.mockRestore();
      Object.assign(URL, { createObjectURL: original.create, revokeObjectURL: original.revoke });
    }
    expect(projectFileName({ id: 5, name: '« »' })).toBe('projet-5.steno');
  });
});

describe('opening a .steno project file', () => {
  it('shows the project, its meetings and the sender, and imports nothing before the click', async () => {
    mocks.inspectMeetingFile.mockResolvedValue(projectPreview({
      transcript: true,
      meetings: [meeting(1), meeting(2, { existing: { meeting_id: 'mine', newer: false, from: null } }), meeting(3)],
    }));
    keep(mount(ImportDialog, { target }));
    keep(mount(ProjectImportDialog, { target }));
    void openStenoBlob(new Blob(['synthetic project file']));
    await settle();
    expect(stenoFiles.pending).toBeNull();
    expect(stenoFiles.pendingProject).not.toBeNull();
    const dialog = target.querySelector('dialog[open]')!;
    expect(dialog.querySelector('h2')?.textContent).toBe('Importer un projet');
    const text = dialog.textContent ?? '';
    for (const fact of ['Synthetic Nova', 'Envoyé par Camille Durand', 'Nom saisi par l’expéditeur, non vérifié.', '3 réunions', '1 déjà présente', 'Transcriptions incluses', 'Synthetic review 3']) {
      expect(text).toContain(fact);
    }
    const tags = [...dialog.querySelectorAll('.tag')].map((x) => x.textContent);
    expect(tags).toEqual(['déjà présente']);
    expect(mocks.importProjectFile).not.toHaveBeenCalled();
    // A new project by default, not confidential; no update offered without a newer export.
    expect(radio('new').checked).toBe(true);
    expect(checkbox('Confidentiel').checked).toBe(false);
    expect(text).not.toContain('Mettre à jour');

    checkbox('Confidentiel').click();
    flushSync();
    button('Importer')!.click();
    await settle();
    expect(mocks.importProjectFile).toHaveBeenCalledWith(btoa('synthetic project file'), { projectId: null, confidential: true, update: false });
    expect(stenoFiles.pendingProject).toBeNull();
    expect(location.hash).toBe('#/projects/12');
    expect(toasts.list.map((x) => x.text)).toContain('Projet importé : 2 réunions importées, 1 déjà présente.');
  });

  it('adds the meetings to the project already made of this file by default, and offers newer exports as an update', async () => {
    mocks.inspectMeetingFile.mockResolvedValue(projectPreview({
      sender: null,
      meetings: [meeting(1, { existing: { meeting_id: 'a', newer: true, from: 'Inès Garnier' } }), meeting(2, { existing: { meeting_id: 'b', newer: false, from: 'Inès Garnier' } })],
      project: { share_id: 'c0ffee00-0000-4000-8000-0000000000aa', name: 'Synthetic Nova', existing: { project_id: 9, name: 'Synthetic Nova (imported)', archived: false } },
    }));
    mocks.importProjectFile.mockResolvedValue({ project_id: 9, project_created: false, meetings: [{ meeting_id: 'a', status: 'updated' }, { meeting_id: 'b', status: 'existing' }] });
    keep(mount(ProjectImportDialog, { target }));
    void openStenoBlob(new Blob(['synthetic project file']));
    await settle();
    const text = target.textContent ?? '';
    expect(text).toContain('Expéditeur non indiqué');
    expect(text).not.toContain('non vérifié');
    expect(text).toContain('Sans transcription');
    expect(text).toContain('Un fichier de ce projet a déjà été importé dans « Synthetic Nova (imported) ».');
    expect(radio('existing').checked).toBe(true);
    const select = target.querySelector<HTMLSelectElement>('select')!;
    expect(select.value).toBe('9');
    // Non-archived projects only.
    expect([...select.options].map((o) => o.textContent)).toEqual(['Choisir un projet…', 'Catalogue', 'Synthetic Nova (imported)']);
    const tags = [...target.querySelectorAll('.tag')].map((x) => x.textContent);
    expect(tags).toEqual(['version plus récente', 'déjà présente']);
    const update = checkbox('Mettre à jour la réunion déjà importée avec cette version plus récente');
    expect(update.checked).toBe(false);
    expect(text).toContain('Import précédent : Inès Garnier.');
    update.click();
    flushSync();
    button('Importer')!.click();
    await settle();
    expect(mocks.importProjectFile).toHaveBeenCalledWith(btoa('synthetic project file'), { projectId: 9, confidential: false, update: true });
    expect(location.hash).toBe('#/projects/9');
    expect(toasts.list.map((x) => x.text)).toContain('Réunions ajoutées au projet : 1 déjà présente, 1 mise à jour.');
  });

  it('opens a project file even when everything in it is already here', async () => {
    mocks.inspectMeetingFile.mockResolvedValue(projectPreview({
      meetings: [meeting(1, { existing: { meeting_id: 'mine', newer: false, from: null } })],
      project: { share_id: 'c0ffee00-0000-4000-8000-0000000000aa', name: 'Synthetic Nova', existing: { project_id: 4, name: 'Archived project', archived: true } },
    }));
    keep(mount(ProjectImportDialog, { target }));
    void openStenoBlob(new Blob(['synthetic project file']));
    await settle();
    expect(location.hash).toBe('#/projects');
    expect(target.querySelector('dialog[open]')).not.toBeNull();
    // The project it went into is archived: a new project by default.
    expect(radio('new').checked).toBe(true);
    expect(target.textContent).not.toContain('a déjà été importé');
  });

  it('asks for the project before adding to one, and keeps the window open on the core’s refusal', async () => {
    mocks.inspectMeetingFile.mockResolvedValue(projectPreview());
    mocks.importProjectFile.mockRejectedValue(new Error('ce projet est archivé'));
    keep(mount(ProjectImportDialog, { target }));
    void openStenoBlob(new Blob(['synthetic project file']));
    await settle();
    radio('existing').click();
    flushSync();
    button('Importer')!.click();
    await settle();
    expect(target.querySelector('[role=alert]')?.textContent).toBe('Choisissez le projet où ajouter les réunions.');
    expect(mocks.importProjectFile).not.toHaveBeenCalled();
    const select = target.querySelector<HTMLSelectElement>('select')!;
    select.value = '3';
    select.dispatchEvent(new Event('change'));
    flushSync();
    button('Importer')!.click();
    await settle();
    expect(mocks.importProjectFile).toHaveBeenCalledWith(btoa('synthetic project file'), { projectId: 3, confidential: false, update: false });
    expect(target.querySelector('[role=alert]')?.textContent).toBe('ce projet est archivé');
    expect(stenoFiles.pendingProject).not.toBeNull();
    button('Annuler')!.click();
    flushSync();
    expect(stenoFiles.pendingProject).toBeNull();
    expect(mocks.importProjectFile).toHaveBeenCalledTimes(1);
  });
});
