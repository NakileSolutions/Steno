import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting, MeetingDetail as Detail, ProjectSummary, SharePreview } from '../types';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import { closeImport, initOpenedFiles, openStenoBlob, shareBlocked, stenoFiles, stenoShareItem } from '../stenoFiles.svelte';
import Menu from '../components/Menu.svelte';
import ShareDialog from '../components/ShareDialog.svelte';
import ImportDialog from '../components/ImportDialog.svelte';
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
  projects.list = [];
});

afterEach(async () => {
  for (const c of components) await unmount(c);
  components = [];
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
    const big = new Blob(['x']);
    Object.defineProperty(big, 'size', { value: 32 * 1024 * 1024 + 1 });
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
});
