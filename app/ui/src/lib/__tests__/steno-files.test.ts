import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting, MeetingDetail as Detail, MeetingSummary, MergeCandidate, MergeOutcome, ProjectSummary, SharePreview } from '../types';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import {
  MAX_FILE_BYTES, cancelPassword, closeImport, initOpenedFiles, openStenoBlob, shareBlocked, stenoFiles, stenoShareItem,
} from '../stenoFiles.svelte';
import { ApiError } from '../errors';
import { toasts } from '../ui.svelte';
import Menu from '../components/Menu.svelte';
import ShareDialog from '../components/ShareDialog.svelte';
import ImportDialog from '../components/ImportDialog.svelte';
import PasswordDialog from '../components/PasswordDialog.svelte';
import MeetingDetail from '../../routes/MeetingDetail.svelte';

const env = vi.hoisted(() => ({ tauri: true }));
const bus = vi.hoisted(() => ({ handlers: new Map<string, (payload: unknown) => void>() }));
const mocks = vi.hoisted(() => ({
  saveMeetingFile: vi.fn(),
  exportMeetingFile: vi.fn(),
  inspectMeetingFile: vi.fn(),
  openMeetingFile: vi.fn(),
  takeOpenedFiles: vi.fn(),
  importMeetingFile: vi.fn(),
  mergeMeetingFile: vi.fn(),
  listMeetings: vi.fn(),
  listProjects: vi.fn(),
  getMeeting: vi.fn(),
}));
vi.mock('../api', () => ({
  get isTauri() {
    return env.tauri;
  },
  fileBase64: async (b: Blob) => btoa(await b.text()),
  api: {
    saveMeetingFile: (...a: unknown[]) => mocks.saveMeetingFile(...a),
    exportMeetingFile: (...a: unknown[]) => mocks.exportMeetingFile(...a),
    inspectMeetingFile: (...a: unknown[]) => mocks.inspectMeetingFile(...a),
    openMeetingFile: (...a: unknown[]) => mocks.openMeetingFile(...a),
    takeOpenedFiles: () => mocks.takeOpenedFiles(),
    importMeetingFile: (...a: unknown[]) => mocks.importMeetingFile(...a),
    mergeMeetingFile: (...a: unknown[]) => mocks.mergeMeetingFile(...a),
    listMeetings: (...a: unknown[]) => mocks.listMeetings(...a),
    listProjects: (...a: unknown[]) => mocks.listProjects(...a),
    getMeeting: (...a: unknown[]) => mocks.getMeeting(...a),
    getMeetingContext: async () => ({ series: null }),
    setMeetingProject: async () => null,
  },
  onEvent: (name: string, handler: (payload: unknown) => void) => {
    bus.handlers.set(name, handler);
    return () => bus.handlers.delete(name);
  },
}));

const meeting: Meeting = {
  id: '2026-11-24-1000-synthetic-review', title: 'Synthetic review', title_source: 'user',
  started_at: '2026-11-24T10:00:00+01:00', ended_at: '2026-11-24T10:45:00+01:00', status: 'done', confidential: false,
  agent_provider: null, correlation: 'off', call_app: null, project_id: null,
};

const preview = (extra: Partial<SharePreview> = {}): SharePreview => ({
  kind: 'meeting', sender: 'Camille Durand', exported_at: '2026-11-25T08:30:00Z', transcript: true,
  meetings: [{ share_id: 'c0ffee00-0000-4000-8000-000000000001', title: 'Synthetic review', started_at: meeting.started_at,
    ended_at: meeting.ended_at, segments: 42, decisions: 2, actions: 3, refs: 1 }],
  existing: null,
  ...extra,
});

const project = (id: number, name: string, archived = false) => ({ id, name, archived }) as ProjectSummary;

const detail = (extra: Partial<Detail> = {}): Detail => ({
  meeting, speakers: [], notes: [], requests: [], report: null, report_versions: [], refs: [], decisions: [], actions: [],
  drafts: [], ...extra,
});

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
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
  for (const m of Object.values(mocks)) m.mockReset();
  mocks.listProjects.mockResolvedValue([project(3, 'Nova'), project(4, 'Archived project', true)]);
  mocks.importMeetingFile.mockResolvedValue({ meeting_id: 'imported-1', status: 'created' });
  stenoFiles.share = null;
  stenoFiles.pending = null;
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
  bus.handlers.clear();
  vi.unstubAllGlobals();
});

describe('sharing a meeting as a .steno file', () => {
  it('is unavailable, with the reason, for a confidential, planned or live meeting', () => {
    expect(shareBlocked(meeting)).toBeNull();
    expect(shareBlocked({ ...meeting, confidential: true })).toBe('Réunion confidentielle : partage impossible.');
    expect(shareBlocked({ ...meeting, status: 'planned' })).toBe('Cette réunion n’a pas encore eu lieu.');
    expect(shareBlocked({ ...meeting, status: 'live' })).toBe('La réunion est encore en cours.');

    keep(mount(Menu, { target, props: { icon: 'share', title: 'Exporter', items: [stenoShareItem({ ...meeting, status: 'live' })] } }));
    target.querySelector<HTMLButtonElement>('button[aria-haspopup]')!.click();
    flushSync();
    const entry = target.querySelector<HTMLButtonElement>('[role=menuitem]')!;
    expect(entry.textContent).toContain('Partager en fichier Sténo…');
    expect(entry.disabled).toBe(true);
    expect(entry.title).toBe('La réunion est encore en cours.');
    entry.click();
    expect(stenoFiles.share).toBeNull();
  });

  it('asks whether the transcript goes in, then opens the save window (app)', async () => {
    mocks.saveMeetingFile.mockResolvedValue('/synthetic/Downloads/2026-11-24-1000-synthetic-review.steno');
    keep(mount(ShareDialog, { target }));
    stenoShareItem(meeting).action();
    flushSync();
    expect(stenoFiles.share?.id).toBe(meeting.id);
    const box = target.querySelector<HTMLInputElement>('input[type=checkbox]')!;
    expect(box.checked).toBe(false);
    expect(target.textContent).toContain('Jamais l’audio, les apartés ni vos notes.');
    expect(mocks.saveMeetingFile).not.toHaveBeenCalled();
    box.click();
    flushSync();
    button('Enregistrer…')!.click();
    await settle();
    expect(mocks.saveMeetingFile).toHaveBeenCalledWith(meeting.id, true);
    expect(stenoFiles.share).toBeNull();

    // Without the transcript, by default; cancelled: nothing saved.
    stenoFiles.share = meeting;
    flushSync();
    button('Enregistrer…')!.click();
    await settle();
    expect(mocks.saveMeetingFile).toHaveBeenLastCalledWith(meeting.id, false);
    stenoFiles.share = meeting;
    flushSync();
    button('Annuler')!.click();
    flushSync();
    expect(stenoFiles.share).toBeNull();
    expect(mocks.saveMeetingFile).toHaveBeenCalledTimes(2);
    expect(mocks.exportMeetingFile).not.toHaveBeenCalled();
  });

  it('downloads the file outside the app', async () => {
    env.tauri = false;
    mocks.exportMeetingFile.mockResolvedValue(btoa('PK synthetic'));
    const created = vi.fn((_: Blob) => 'blob:synthetic');
    const original = { create: URL.createObjectURL, revoke: URL.revokeObjectURL };
    Object.assign(URL, { createObjectURL: created, revokeObjectURL: () => {} });
    const downloads: string[] = [];
    const click = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (this: HTMLAnchorElement) {
      downloads.push(this.download);
    });
    try {
      keep(mount(ShareDialog, { target }));
      stenoFiles.share = meeting;
      flushSync();
      button('Télécharger')!.click();
      await settle();
      expect(mocks.exportMeetingFile).toHaveBeenCalledWith(meeting.id, false);
      expect(mocks.saveMeetingFile).not.toHaveBeenCalled();
      expect(downloads).toEqual([`${meeting.id}.steno`]);
      expect(await created.mock.calls[0][0].text()).toBe('PK synthetic');
    } finally {
      click.mockRestore();
      Object.assign(URL, { createObjectURL: original.create, revokeObjectURL: original.revoke });
    }
  });
});

describe('opening a .steno file', () => {
  it('shows what the file holds and imports nothing before the click', async () => {
    mocks.inspectMeetingFile.mockResolvedValue(preview());
    keep(mount(ImportDialog, { target }));
    void openStenoBlob(new Blob(['synthetic file']));
    await settle();
    expect(mocks.inspectMeetingFile).toHaveBeenCalledWith(btoa('synthetic file'));
    const text = target.textContent ?? '';
    for (const fact of ['Synthetic review', 'Envoyée par Camille Durand', 'Nom saisi par l’expéditeur, non vérifié.', '42 phrases', '2 décisions', '3 actions', '1 lien', 'Transcription incluse']) {
      expect(text).toContain(fact);
    }
    expect(mocks.importMeetingFile).not.toHaveBeenCalled();
    // Existing, non-archived projects; none by default. Not confidential by default.
    const select = target.querySelector<HTMLSelectElement>('select')!;
    expect([...select.options].map((o) => o.textContent)).toEqual(['Sans projet', 'Nova']);
    expect(select.value).toBe('');
    const confidential = target.querySelector<HTMLInputElement>('input[type=checkbox]')!;
    expect(confidential.checked).toBe(false);

    select.value = '3';
    select.dispatchEvent(new Event('change'));
    confidential.click();
    flushSync();
    button('Importer')!.click();
    await settle();
    expect(mocks.importMeetingFile).toHaveBeenCalledWith(btoa('synthetic file'), { projectId: 3, confidential: true });
    expect(stenoFiles.pending).toBeNull();
    expect(location.hash).toBe('#/meetings/imported-1');
  });

  it('says when the sender is not given and when the transcript is not in the file', async () => {
    mocks.inspectMeetingFile.mockResolvedValue(preview({ sender: null, transcript: false }));
    keep(mount(ImportDialog, { target }));
    void openStenoBlob(new Blob(['synthetic file']));
    await settle();
    expect(target.textContent).toContain('Expéditeur non indiqué');
    expect(target.textContent).toContain('Sans transcription');
    expect(target.textContent).not.toContain('non vérifié');
  });

  it('shows the core’s refusal and keeps the window open', async () => {
    mocks.inspectMeetingFile.mockResolvedValue(preview());
    mocks.importMeetingFile.mockRejectedValue(new Error('ce projet est archivé'));
    keep(mount(ImportDialog, { target }));
    void openStenoBlob(new Blob(['synthetic file']));
    await settle();
    button('Importer')!.click();
    await settle();
    expect(target.querySelector('[role=alert]')?.textContent).toBe('ce projet est archivé');
    expect(stenoFiles.pending).not.toBeNull();
    button('Annuler')!.click();
    flushSync();
    expect(stenoFiles.pending).toBeNull();
    expect(mocks.importMeetingFile).toHaveBeenCalledTimes(1);
  });

  it('opens a file already imported directly, without a window', async () => {
    mocks.inspectMeetingFile.mockResolvedValue(preview({ existing: { meeting_id: meeting.id, newer: false, from: 'Camille Durand' } }));
    keep(mount(ImportDialog, { target }));
    await openStenoBlob(new Blob(['synthetic file']));
    flushSync();
    expect(location.hash).toBe(`#/meetings/${meeting.id}`);
    expect(stenoFiles.pending).toBeNull();
    expect(stenoFiles.update).toBeNull();
    expect(target.querySelector('dialog[open]')).toBeNull();
    expect(mocks.importMeetingFile).not.toHaveBeenCalled();
  });

  it('refuses a file over the bound before reading it', async () => {
    // The core's bound: 32 MiB, plus what a password adds.
    expect(MAX_FILE_BYTES).toBe(32 * 1024 * 1024 + 77);
    const big = new Blob(['x']);
    Object.defineProperty(big, 'size', { value: MAX_FILE_BYTES + 1 });
    await openStenoBlob(big);
    expect(mocks.inspectMeetingFile).not.toHaveBeenCalled();
    expect(stenoFiles.pending).toBeNull();
  });

  it('opens the files received from the OS, read by the core from their path', async () => {
    mocks.takeOpenedFiles.mockResolvedValueOnce(['/synthetic/review.steno']).mockResolvedValue([]);
    mocks.openMeetingFile.mockResolvedValue({ data: 'b3BlbmVk', preview: preview() });
    keep(mount(ImportDialog, { target }));
    const un = initOpenedFiles();
    await settle();
    expect(mocks.openMeetingFile).toHaveBeenCalledWith('/synthetic/review.steno');
    expect(target.textContent).toContain('Envoyée par Camille Durand');
    button('Importer')!.click();
    await settle();
    expect(mocks.importMeetingFile).toHaveBeenCalledWith('b3BlbmVk', { projectId: null, confidential: false });
    // Later files: the event tells the page to take them.
    mocks.takeOpenedFiles.mockResolvedValueOnce(['/synthetic/second.steno']);
    bus.handlers.get('steno://opened-files')?.(null);
    await settle();
    expect(mocks.openMeetingFile).toHaveBeenLastCalledWith('/synthetic/second.steno');
    un();
  });
});

describe('merging a received meeting into an existing one', () => {
  /** One of the user's meetings, as the meeting list gives it. */
  const summary = (id: string, title: string, extra: Partial<MeetingSummary> = {}): MeetingSummary => ({
    ...meeting, id, title, correlated: false, open_actions: 0, segment_count: 10, snippet: null, ...extra,
  });
  const candidate = (id: string, title: string, overlap: number, confidential = false): MergeCandidate => ({
    meeting_id: id, title, started_at: meeting.started_at, ended_at: meeting.ended_at, overlap_seconds: overlap, confidential,
  });
  const merged: MergeOutcome = {
    meeting_id: 'own-review', sentences_added: 2, sentences_skipped_as_duplicates: 40, actions_added: 1, decisions_added: 0,
    refs_added: 1, summary_queued: true,
  };
  const radio = (name: string) =>
    [...target.querySelectorAll<HTMLLabelElement>('label')].find((l) => l.textContent?.includes(name))?.querySelector<HTMLInputElement>('input[type=radio]');
  const targets = () => [...target.querySelectorAll<HTMLInputElement>('input[name=merge-target]')];
  const listed = () => targets().map((i) => i.closest('label')?.querySelector('.ttitle')?.textContent);

  beforeEach(() => {
    mocks.listMeetings.mockResolvedValue([
      summary('own-review', 'Own review'),
      summary('half-hour', 'Half-hour sync'),
      summary('revision', 'Révision hebdomadaire'),
      summary('secret', 'Entretien', { confidential: true }),
      summary('live-call', 'Live call', { status: 'live' }),
      summary('planned', 'Planned review', { status: 'planned' }),
    ]);
    mocks.mergeMeetingFile.mockResolvedValue(merged);
  });

  it('offers the meeting at the same time, preselected, and merges only on the click', async () => {
    mocks.inspectMeetingFile.mockResolvedValue(preview({ merge_candidates: [candidate('own-review', 'Own review', 2700), candidate('half-hour', 'Half-hour sync', 1800)] }));
    keep(mount(ImportDialog, { target }));
    void openStenoBlob(new Blob(['synthetic file']));
    await settle();
    // A meeting at the same time: merging is the default, the meeting is named next to the choice.
    expect(radio('Fusionner avec une réunion existante')?.checked).toBe(true);
    expect(radio('Nouvelle réunion')?.checked).toBe(false);
    expect(target.textContent).toContain('« Own review » a eu lieu en même temps');
    await settle();
    // The longest overlap preselected, then the others at the same time, then the recent meetings
    // that may take a merge (never one being listened to or planned).
    expect(targets().find((i) => i.checked)?.value).toBe('own-review');
    expect(listed()).toEqual(['Own review', 'Half-hour sync', 'Révision hebdomadaire', 'Entretien']);
    expect(target.textContent).toContain('45 min en même temps');
    expect(target.textContent).toContain('Le titre, le projet et la confidentialité restent ceux de « Own review ».');
    expect(target.querySelector('select')).toBeNull();
    expect(mocks.mergeMeetingFile).not.toHaveBeenCalled();

    button('Fusionner')!.click();
    await settle();
    expect(mocks.mergeMeetingFile).toHaveBeenCalledWith(btoa('synthetic file'), 'own-review');
    expect(mocks.importMeetingFile).not.toHaveBeenCalled();
    expect(stenoFiles.pending).toBeNull();
    expect(location.hash).toBe('#/meetings/own-review');
    expect(toasts.list.map((t) => t.text)).toContain(
      'Réunion fusionnée : 2 phrases ajoutées (40 déjà présentes) ; 1 action, 0 décision et 1 lien ajoutés. Un nouveau compte rendu est en préparation.',
    );
  });

  it('without a meeting at the same time, preselects none and searches the recent meetings by title', async () => {
    mocks.inspectMeetingFile.mockResolvedValue(preview());
    keep(mount(ImportDialog, { target }));
    void openStenoBlob(new Blob(['synthetic file']));
    await settle();
    expect(target.textContent).not.toContain('en même temps');
    // No meeting at the same time: a new meeting by default.
    expect(radio('Nouvelle réunion')?.checked).toBe(true);
    radio('Fusionner avec une réunion existante')!.click();
    await settle();
    expect(targets().some((i) => i.checked)).toBe(false);
    expect(button('Fusionner')!.disabled).toBe(true);
    // Case and accents do not matter.
    const search = target.querySelector<HTMLInputElement>('input[type=search]')!;
    type(search, 'REVISION');
    expect(listed()).toEqual(['Révision hebdomadaire']);
    type(search, 'nothing like it');
    expect(listed()).toEqual([]);
    expect(target.textContent).toContain('Aucune réunion trouvée.');
    // A confidential meeting: said that it stays so.
    type(search, '');
    radio('Entretien')!.click();
    flushSync();
    expect(target.textContent).toContain('Réunion confidentielle : elle le reste, et son compte rendu n’est rédigé que par l’IA locale.');
    radio('Révision hebdomadaire')!.click();
    flushSync();
    button('Fusionner')!.click();
    await settle();
    expect(mocks.mergeMeetingFile).toHaveBeenCalledWith(btoa('synthetic file'), 'revision');
  });

  it('goes back to a new meeting, and merges a protected file with its password', async () => {
    mocks.inspectMeetingFile.mockResolvedValue(preview({ merge_candidates: [candidate('own-review', 'Own review', 2700)] }));
    keep(mount(ImportDialog, { target }));
    void openStenoBlob(new Blob(['synthetic file']));
    await settle();
    expect(radio('Fusionner avec une réunion existante')?.checked).toBe(true);
    radio('Nouvelle réunion')!.click();
    flushSync();
    expect(target.querySelector('select')).not.toBeNull();
    button('Importer')!.click();
    await settle();
    expect(mocks.importMeetingFile).toHaveBeenCalledWith(btoa('synthetic file'), { projectId: null, confidential: false });
    expect(mocks.mergeMeetingFile).not.toHaveBeenCalled();

    stenoFiles.pending = { data: 'bG9ja2Vk', password: 'synthétique-42', preview: preview({ merge_candidates: [candidate('own-review', 'Own review', 2700)] }) };
    await settle();
    radio('Fusionner avec une réunion existante')!.click();
    await settle();
    button('Fusionner')!.click();
    await settle();
    expect(mocks.mergeMeetingFile).toHaveBeenCalledWith('bG9ja2Vk', 'own-review', 'synthétique-42');
  });

  it('shows the core’s refusal of a merge and keeps the window open', async () => {
    mocks.inspectMeetingFile.mockResolvedValue(preview({ merge_candidates: [candidate('own-review', 'Own review', 2700)] }));
    mocks.mergeMeetingFile.mockRejectedValue(new Error('un compte rendu est déjà en cours de rédaction'));
    keep(mount(ImportDialog, { target }));
    void openStenoBlob(new Blob(['synthetic file']));
    await settle();
    radio('Fusionner avec une réunion existante')!.click();
    await settle();
    button('Fusionner')!.click();
    await settle();
    expect(target.querySelector('[role=alert]')?.textContent).toBe('un compte rendu est déjà en cours de rédaction');
    expect(stenoFiles.pending).not.toBeNull();
  });

  it('opens the meeting a file was merged into, without a window', async () => {
    mocks.inspectMeetingFile.mockResolvedValue(preview({ existing: { meeting_id: 'own-review', newer: false, from: 'Camille Durand', merged: true } }));
    keep(mount(ImportDialog, { target }));
    await openStenoBlob(new Blob(['synthetic file']));
    flushSync();
    expect(location.hash).toBe('#/meetings/own-review');
    expect(target.querySelector('dialog[open]')).toBeNull();
    expect(mocks.mergeMeetingFile).not.toHaveBeenCalled();
  });
});

describe('an imported meeting', () => {
  async function showMeeting(d: Detail) {
    mocks.getMeeting.mockResolvedValue(d);
    location.hash = `#/meetings/${meeting.id}?tab=notes`;
    router.route = { path: `/meetings/${meeting.id}`, parts: ['meetings', meeting.id], query: { tab: 'notes' } };
    keep(mount(MeetingDetail, { target, props: { id: meeting.id } }));
    await settle();
  }

  it('says who it was imported from, as plain text', async () => {
    await showMeeting(detail({ import: { from: '<b>Camille</b>', imported_at: '2026-11-26T09:00:00+01:00', exported_at: '2026-11-25T08:30:00Z' } }));
    const line = target.querySelector('.imported')!;
    expect(line.textContent?.trim()).toBe('Importée de <b>Camille</b> le 26 novembre 2026 (exportée le 25 novembre 2026)');
    expect(line.querySelector('b')).toBeNull();
  });

  it('shows nothing of the kind for the user’s own meeting', async () => {
    await showMeeting(detail());
    expect(target.querySelector('.imported')).toBeNull();
    expect(target.querySelector('.update')).toBeNull();
  });

  it('offers a newer export with both senders, and updates only on the click', async () => {
    const newer = preview({ sender: 'Camille Durand', existing: { meeting_id: meeting.id, newer: true, from: 'C. Durand' } });
    mocks.inspectMeetingFile.mockResolvedValue(newer);
    mocks.importMeetingFile.mockResolvedValue({ meeting_id: meeting.id, status: 'updated' });
    await openStenoBlob(new Blob(['newer file']));
    expect(location.hash).toBe(`#/meetings/${meeting.id}`);
    expect(stenoFiles.update?.meetingId).toBe(meeting.id);
    await showMeeting(detail({ import: { from: 'C. Durand', imported_at: '2026-11-26T09:00:00+01:00', exported_at: '2026-11-25T08:30:00Z' } }));
    const banner = target.querySelector('.update')!;
    expect(banner.textContent).toContain('Une version plus récente de cette réunion a été reçue de Camille Durand.');
    expect(banner.textContent).toContain('Import précédent : C. Durand.');
    expect(mocks.importMeetingFile).not.toHaveBeenCalled();
    button('Mettre à jour')!.click();
    await settle();
    expect(mocks.importMeetingFile).toHaveBeenCalledWith(btoa('newer file'), { update: true });
    expect(stenoFiles.update).toBeNull();
    expect(target.querySelector('.update')).toBeNull();
  });

  it('merges the new content of a newer export of a file merged into it, only on the click', async () => {
    mocks.mergeMeetingFile.mockResolvedValue({
      meeting_id: meeting.id, sentences_added: 1, sentences_skipped_as_duplicates: 4, actions_added: 0, decisions_added: 1,
      refs_added: 0, summary_queued: true,
    });
    stenoFiles.update = {
      meetingId: meeting.id, data: 'bmV3ZXI=',
      preview: preview({ sender: 'Camille Durand', existing: { meeting_id: meeting.id, newer: true, from: 'C. Durand', merged: true } }),
    };
    await showMeeting(detail());
    const banner = target.querySelector('.update')!;
    expect(banner.textContent).toContain('Une version plus récente du fichier fusionné dans cette réunion a été reçue de Camille Durand.');
    expect(banner.textContent).toContain('Fusion précédente : C. Durand.');
    expect(banner.textContent).toContain('Seul son nouveau contenu est ajouté : rien de la réunion n’est retiré.');
    expect(mocks.mergeMeetingFile).not.toHaveBeenCalled();
    button('Mettre à jour')!.click();
    await settle();
    expect(mocks.mergeMeetingFile).toHaveBeenCalledWith('bmV3ZXI=', meeting.id);
    expect(mocks.importMeetingFile).not.toHaveBeenCalled();
    expect(stenoFiles.update).toBeNull();
    expect(toasts.list.map((t) => t.text)).toContain(
      'Réunion fusionnée : 1 phrase ajoutée (4 déjà présentes) ; 0 action, 1 décision et 0 lien ajoutés. Un nouveau compte rendu est en préparation.',
    );
  });

  it('forgets the newer export when it is ignored', async () => {
    stenoFiles.update = { meetingId: meeting.id, data: 'bmV3ZXI=', preview: preview({ sender: null, existing: { meeting_id: meeting.id, newer: true, from: null } }) };
    await showMeeting(detail());
    expect(target.querySelector('.update')?.textContent).toContain('expéditeur non indiqué');
    button('Ignorer')!.click();
    flushSync();
    expect(stenoFiles.update).toBeNull();
    expect(target.querySelector('.update')).toBeNull();
    expect(mocks.importMeetingFile).not.toHaveBeenCalled();
  });

  it('updates a protected newer export with the password it was opened with', async () => {
    mocks.importMeetingFile.mockResolvedValue({ meeting_id: meeting.id, status: 'updated' });
    stenoFiles.update = {
      meetingId: meeting.id, data: 'bG9ja2Vk', password: 'synthétique-42',
      preview: preview({ existing: { meeting_id: meeting.id, newer: true, from: null } }),
    };
    await showMeeting(detail());
    button('Mettre à jour')!.click();
    await settle();
    expect(mocks.importMeetingFile).toHaveBeenCalledWith('bG9ja2Vk', { update: true, password: 'synthétique-42' });
    expect(stenoFiles.update).toBeNull();
  });
});

/** Types `value` in `input`, as the user would. */
function type(input: HTMLInputElement, value: string) {
  input.value = value;
  input.dispatchEvent(new Event('input', { bubbles: true }));
  flushSync();
}

describe('protecting a shared file with a password', () => {
  const passwordFields = () => [...target.querySelectorAll<HTMLInputElement>('input[type=password]')];
  const protect = () => target.querySelectorAll<HTMLInputElement>('input[type=checkbox]')[1];

  it('asks for the password twice, refuses a short or mismatched one, and sends it only when ticked', async () => {
    mocks.saveMeetingFile.mockResolvedValue('/synthetic/Downloads/review.steno');
    keep(mount(ShareDialog, { target }));
    stenoFiles.share = meeting;
    flushSync();
    expect(protect().checked).toBe(false);
    expect(passwordFields()).toHaveLength(0);
    protect().click();
    flushSync();
    const [password, confirmation] = passwordFields();
    expect([password.autocomplete, confirmation.autocomplete]).toEqual(['new-password', 'new-password']);
    expect(target.textContent).toContain('Le mot de passe ne peut pas être récupéré');
    expect(target.textContent).toContain('par un autre moyen que le fichier');

    // Too short: said, nothing saved.
    type(password, 'court');
    type(confirmation, 'court');
    button('Enregistrer…')!.click();
    await settle();
    expect(target.querySelector('[role=alert]')?.textContent).toBe('Au moins 8 caractères.');
    expect(mocks.saveMeetingFile).not.toHaveBeenCalled();
    // Long enough, but the two differ.
    type(password, 'synthétique-42');
    type(confirmation, 'synthétique-43');
    button('Enregistrer…')!.click();
    await settle();
    expect(target.querySelector('[role=alert]')?.textContent).toBe('Les mots de passe ne correspondent pas.');
    expect(mocks.saveMeetingFile).not.toHaveBeenCalled();
    // The same twice: saved with it.
    type(confirmation, 'synthétique-42');
    expect(target.querySelector('[role=alert]')).toBeNull();
    button('Enregistrer…')!.click();
    await settle();
    expect(mocks.saveMeetingFile).toHaveBeenCalledWith(meeting.id, false, 'synthétique-42');
    expect(stenoFiles.share).toBeNull();

    // Reopened: unticked and empty. Typed, then unticked: the password is not sent.
    stenoFiles.share = meeting;
    flushSync();
    expect(protect().checked).toBe(false);
    protect().click();
    flushSync();
    expect(passwordFields().map((f) => f.value)).toEqual(['', '']);
    type(passwordFields()[0], 'synthétique-42');
    protect().click();
    flushSync();
    button('Enregistrer…')!.click();
    await settle();
    expect(mocks.saveMeetingFile).toHaveBeenLastCalledWith(meeting.id, false);
  });

  it('downloads a protected file outside the app', async () => {
    env.tauri = false;
    mocks.exportMeetingFile.mockResolvedValue(btoa('STENOENC synthetic'));
    const original = { create: URL.createObjectURL, revoke: URL.revokeObjectURL };
    Object.assign(URL, { createObjectURL: () => 'blob:synthetic', revokeObjectURL: () => {} });
    const click = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {});
    try {
      keep(mount(ShareDialog, { target }));
      stenoFiles.share = meeting;
      flushSync();
      protect().click();
      flushSync();
      for (const field of passwordFields()) type(field, 'pâte à crêpes');
      button('Télécharger')!.click();
      await settle();
      expect(mocks.exportMeetingFile).toHaveBeenCalledWith(meeting.id, false, 'pâte à crêpes');
    } finally {
      click.mockRestore();
      Object.assign(URL, { createObjectURL: original.create, revokeObjectURL: original.revoke });
    }
  });
});

describe('opening a protected file', () => {
  const PASSWORD = 'synthétique-42';
  const required = () => new ApiError('Ce fichier Sténo est protégé par un mot de passe.', 'password_required');
  const prompt = () => target.querySelector<HTMLDialogElement>('dialog[aria-labelledby=password-title]')!;
  const promptButton = (text: string) => [...prompt().querySelectorAll('button')].find((b) => b.textContent?.trim() === text)!;

  /** The core's answers: protected without a password, refused with another one. */
  function protectedFile(read: ReturnType<typeof vi.fn>, answer: unknown) {
    read.mockImplementation(async (_data: string, password?: string) => {
      if (password === undefined) throw required();
      if (password !== PASSWORD) throw new ApiError('Mot de passe incorrect ou fichier endommagé.');
      return answer;
    });
  }

  it('asks for the password, shows a refusal and lets the user try again, then imports with it', async () => {
    protectedFile(mocks.inspectMeetingFile, preview());
    keep(mount(PasswordDialog, { target }));
    keep(mount(ImportDialog, { target }));
    void openStenoBlob(new Blob(['locked file']));
    await settle();
    expect(prompt().open).toBe(true);
    expect(prompt().textContent).toContain('Fichier protégé par un mot de passe');
    expect(stenoFiles.pending).toBeNull();
    const field = prompt().querySelector<HTMLInputElement>('input[type=password]')!;
    expect(promptButton('Ouvrir').disabled).toBe(true);

    type(field, 'pas le bon');
    promptButton('Ouvrir').click();
    await settle();
    expect(prompt().querySelector('[role=alert]')?.textContent).toBe('Mot de passe incorrect ou fichier endommagé.');
    expect(prompt().open).toBe(true);
    expect(stenoFiles.pending).toBeNull();

    type(field, PASSWORD);
    promptButton('Ouvrir').click();
    await settle();
    expect(prompt().open).toBe(false);
    expect(stenoFiles.locked).toBeNull();
    expect(mocks.inspectMeetingFile.mock.calls).toEqual([[btoa('locked file')], [btoa('locked file'), 'pas le bon'], [btoa('locked file'), PASSWORD]]);
    expect(target.textContent).toContain('Envoyée par Camille Durand');
    button('Importer')!.click();
    await settle();
    expect(mocks.importMeetingFile).toHaveBeenCalledWith(btoa('locked file'), { projectId: null, confidential: false, password: PASSWORD });
    expect(stenoFiles.pending).toBeNull();
  });

  it('opens nothing when the user cancels, and the next file still opens', async () => {
    protectedFile(mocks.inspectMeetingFile, preview());
    keep(mount(PasswordDialog, { target }));
    keep(mount(ImportDialog, { target }));
    void openStenoBlob(new Blob(['locked file']));
    await settle();
    expect(prompt().open).toBe(true);
    promptButton('Annuler').click();
    await settle();
    expect(prompt().open).toBe(false);
    expect(stenoFiles.locked).toBeNull();
    expect(stenoFiles.pending).toBeNull();
    expect(mocks.importMeetingFile).not.toHaveBeenCalled();
    expect(mocks.inspectMeetingFile).toHaveBeenCalledTimes(1);

    mocks.inspectMeetingFile.mockReset().mockResolvedValue(preview());
    void openStenoBlob(new Blob(['plain file']));
    await settle();
    expect(stenoFiles.pending?.data).toBe(btoa('plain file'));
    expect(stenoFiles.pending?.password).toBeUndefined();
  });

  it('asks for the password of a file received from the OS', async () => {
    mocks.takeOpenedFiles.mockResolvedValueOnce(['/synthetic/locked.steno']).mockResolvedValue([]);
    protectedFile(mocks.openMeetingFile, { data: 'bG9ja2Vk', preview: preview() });
    keep(mount(PasswordDialog, { target }));
    keep(mount(ImportDialog, { target }));
    const un = initOpenedFiles();
    await settle();
    expect(prompt().open).toBe(true);
    type(prompt().querySelector<HTMLInputElement>('input[type=password]')!, PASSWORD);
    promptButton('Ouvrir').click();
    await settle();
    expect(mocks.openMeetingFile.mock.calls).toEqual([['/synthetic/locked.steno'], ['/synthetic/locked.steno', PASSWORD]]);
    button('Importer')!.click();
    await settle();
    expect(mocks.importMeetingFile).toHaveBeenCalledWith('bG9ja2Vk', { projectId: null, confidential: false, password: PASSWORD });
    un();
  });

  it('asks for no password when the file is refused for another reason', async () => {
    mocks.inspectMeetingFile.mockRejectedValue(new ApiError('Ce fichier n’est pas un fichier Sténo.'));
    keep(mount(PasswordDialog, { target }));
    await openStenoBlob(new Blob(['not a steno file']));
    flushSync();
    expect(stenoFiles.locked).toBeNull();
    expect(prompt().open).toBe(false);
    expect(toasts.list.map((t) => t.text)).toContain('Ce fichier n’est pas un fichier Sténo.');
  });
});
