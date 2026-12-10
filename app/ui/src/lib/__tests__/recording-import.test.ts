import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ProjectSummary, RecordingImport, RecordingPreview } from '../types';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import { closeRecordingImport, initRecordingImport, isRecordingPath, openRecordingPath, pickRecording, recordings } from '../recordingImport.svelte';
import { toasts } from '../ui.svelte';
import RecordingImportDialog from '../components/RecordingImportDialog.svelte';

const env = vi.hoisted(() => ({ tauri: true }));
const bus = vi.hoisted(() => ({ handlers: new Map<string, (payload: unknown) => void>() }));
const mocks = vi.hoisted(() => ({
  pickRecording: vi.fn(),
  inspectRecording: vi.fn(),
  importRecording: vi.fn(),
  cancelRecordingImport: vi.fn(),
  recordingImport: vi.fn(),
  listProjects: vi.fn(),
}));
vi.mock('../api', () => ({
  get isTauri() {
    return env.tauri;
  },
  api: {
    pickRecording: () => mocks.pickRecording(),
    inspectRecording: (...a: unknown[]) => mocks.inspectRecording(...a),
    importRecording: (...a: unknown[]) => mocks.importRecording(...a),
    cancelRecordingImport: (...a: unknown[]) => mocks.cancelRecordingImport(...a),
    recordingImport: () => mocks.recordingImport(),
    listProjects: (...a: unknown[]) => mocks.listProjects(...a),
  },
  onEvent: (name: string, handler: (payload: unknown) => void) => {
    bus.handlers.set(name, handler);
    return () => bus.handlers.delete(name);
  },
}));

const preview: RecordingPreview = {
  path: '/home/demo/Atelier_Hublot.m4a', file_name: 'Atelier_Hublot.m4a', size: 18_400_000, title: 'Atelier Hublot',
  started_at: '2026-10-05T14:00:00+02:00',
};

const running = (extra: Partial<RecordingImport> = {}): RecordingImport => ({
  id: 'import-1', file_name: preview.file_name, title: 'Atelier Hublot', state: 'running', stage: 'transcribe', done: 300, total: 600,
  sentences: 12, confidential: true, meeting_id: null, error: null, cancelled_by: null, ...extra,
});

let components: ReturnType<typeof mount>[] = [];
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const button = (text: string) => [...target.querySelectorAll('button')].find((b) => b.textContent?.trim() === text);
const field = (label: string) => target.querySelector<HTMLInputElement | HTMLTextAreaElement>(`[aria-label="${label}"]`)!;

beforeEach(() => {
  env.tauri = true;
  target = document.createElement('div');
  document.body.appendChild(target);
  location.hash = '#/meetings';
  router.route = { path: '/meetings', parts: ['meetings'], query: {} };
  HTMLDialogElement.prototype.showModal = function (this: HTMLDialogElement) {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function (this: HTMLDialogElement) {
    this.open = false;
  };
  for (const m of Object.values(mocks)) m.mockReset();
  mocks.listProjects.mockResolvedValue([{ id: 3, name: 'Hublot', archived: false } as ProjectSummary]);
  mocks.inspectRecording.mockResolvedValue(preview);
  mocks.importRecording.mockResolvedValue(running({ stage: 'starting', done: 0, total: 0, sentences: 0 }));
  mocks.cancelRecordingImport.mockResolvedValue(null);
  mocks.recordingImport.mockResolvedValue(null);
  recordings.current = null;
  recordings.dragging = false;
  projects.list = [];
  toasts.list = [];
});

afterEach(async () => {
  for (const c of components) await unmount(c);
  components = [];
  closeRecordingImport();
  target.remove();
  bus.handlers.clear();
});

describe('recording import', () => {
  it('knows audio and video files by their extension', () => {
    for (const p of ['/a/b.WAV', '/a/memo.m4a', 'C:\\x\\film.mov', '/a/b.opus', '/a/b.flac', '/a/b.mp4']) expect(isRecordingPath(p)).toBe(true);
    for (const p of ['/a/b.steno', '/a/b.txt', '/a/mp3', '/a/.wav']) expect(isRecordingPath(p)).toBe(false);
  });

  it('fills the form from the file, imports with the choices made and opens the meeting at the end', async () => {
    keep(mount(RecordingImportDialog, { target }));
    initRecordingImport();
    await openRecordingPath(preview.path);
    await settle();
    expect(mocks.inspectRecording).toHaveBeenCalledWith(preview.path);
    expect(target.textContent).toContain('Atelier_Hublot.m4a');
    expect(field('Titre de la réunion importée').value).toBe('Atelier Hublot');
    expect(mocks.importRecording).not.toHaveBeenCalled();

    const title = field('Titre de la réunion importée');
    title.value = 'Atelier lot deux';
    title.dispatchEvent(new Event('input'));
    const select = target.querySelector<HTMLSelectElement>('select')!;
    select.value = '3';
    select.dispatchEvent(new Event('change'));
    target.querySelector<HTMLInputElement>('input[type=checkbox]')!.click();
    const context = field('Contexte de la réunion importée');
    context.value = 'Recette du banc de test.';
    context.dispatchEvent(new Event('input'));
    flushSync();
    button('Importer')!.click();
    await settle();
    expect(mocks.importRecording).toHaveBeenCalledWith(preview.path, expect.objectContaining({
      title: 'Atelier lot deux', projectId: 3, confidential: true, context: 'Recette du banc de test.',
    }));
    const [, options] = mocks.importRecording.mock.calls[0];
    expect(new Date(options.startedAt).getTime()).toBe(new Date(preview.started_at!).getTime());

    // Progress, then the meeting.
    bus.handlers.get('steno://recording-import')!(running());
    await settle();
    expect(target.textContent).toContain('Transcription…');
    expect(target.textContent).toContain('50 %');
    expect(target.textContent).toContain('12 phrases reconnues');
    bus.handlers.get('steno://recording-import')!(running({ state: 'done', meeting_id: 'm-imported' }));
    await settle();
    expect(location.hash).toBe('#/meetings/m-imported');
    expect(recordings.open).toBe(false);
    expect(toasts.list.map((t) => t.text)).toContain('Enregistrement importé.');
  });

  it('cancels a running import and says no meeting was created', async () => {
    keep(mount(RecordingImportDialog, { target }));
    initRecordingImport();
    await openRecordingPath(preview.path);
    await settle();
    button('Importer')!.click();
    await settle();
    bus.handlers.get('steno://recording-import')!(running());
    await settle();
    button('Annuler l’import')!.click();
    await settle();
    expect(mocks.cancelRecordingImport).toHaveBeenCalledWith('import-1');
    bus.handlers.get('steno://recording-import')!(running({ state: 'cancelled' }));
    await settle();
    expect(recordings.open).toBe(false);
    expect(toasts.list.map((t) => t.text)).toContain('Import annulé : aucune réunion créée.');
  });

  it('says the import was cancelled because listening started, and that it can be run again', async () => {
    keep(mount(RecordingImportDialog, { target }));
    initRecordingImport();
    await openRecordingPath(preview.path);
    await settle();
    button('Importer')!.click();
    await settle();
    bus.handlers.get('steno://recording-import')!(running());
    await settle();
    bus.handlers.get('steno://recording-import')!(running({ state: 'cancelled', cancelled_by: 'listening' }));
    await settle();
    // Not closed as after the user's own cancel: the window says why.
    expect(recordings.open).toBe(true);
    expect(target.querySelector('[role=status]')?.textContent).toContain('l’écoute d’une réunion a démarré');
    expect(target.textContent).toContain('Relancez l’import une fois l’écoute arrêtée.');
    expect(button('Annuler l’import')).toBeUndefined();
    expect(target.querySelector('[role=alert]')).toBeNull();
    expect(toasts.list).toEqual([]);
    button('Fermer')!.click();
    await settle();
    expect(recordings.open).toBe(false);
  });

  it('tells with a toast when the window was closed', async () => {
    keep(mount(RecordingImportDialog, { target }));
    initRecordingImport();
    await openRecordingPath(preview.path);
    await settle();
    button('Importer')!.click();
    await settle();
    button('Fermer')!.click();
    await settle();
    expect(recordings.open).toBe(false);
    bus.handlers.get('steno://recording-import')!(running({ state: 'cancelled', cancelled_by: 'listening' }));
    await settle();
    expect(toasts.list.map((t) => t.text)).toContain('Import annulé car l’écoute a démarré. Relancez-le après la réunion.');
  });

  it('shows why a file could not be imported', async () => {
    keep(mount(RecordingImportDialog, { target }));
    initRecordingImport();
    await openRecordingPath(preview.path);
    await settle();
    button('Importer')!.click();
    await settle();
    bus.handlers.get('steno://recording-import')!(running({ state: 'failed', error: 'Ce fichier est endommagé ou incomplet.' }));
    await settle();
    expect(target.querySelector('[role=alert]')?.textContent).toBe('Ce fichier est endommagé ou incomplet.');
    expect(target.textContent).toContain('Aucune réunion n’a été créée.');
  });

  it('asks for the path outside the app, and reports a refused file without opening the window', async () => {
    env.tauri = false;
    keep(mount(RecordingImportDialog, { target }));
    await pickRecording();
    await settle();
    expect(mocks.pickRecording).not.toHaveBeenCalled();
    expect(field('Chemin du fichier audio ou vidéo')).toBeTruthy();
    closeRecordingImport();
    mocks.inspectRecording.mockRejectedValue(new Error('Format de fichier non pris en charge.'));
    await openRecordingPath('/home/demo/notes.txt');
    await settle();
    expect(recordings.open).toBe(false);
    expect(toasts.list.map((t) => t.text).join(' ')).toContain('Format de fichier non pris en charge.');
  });

  it('opens the system dialog in the app, and does nothing when it is cancelled', async () => {
    mocks.pickRecording.mockResolvedValue(null);
    await pickRecording();
    expect(recordings.open).toBe(false);
    mocks.pickRecording.mockResolvedValue(preview.path);
    await pickRecording();
    expect(mocks.inspectRecording).toHaveBeenCalledWith(preview.path);
    expect(recordings.open).toBe(true);
  });
});

function keep(component: ReturnType<typeof mount>) {
  components.push(component);
  flushSync();
}
