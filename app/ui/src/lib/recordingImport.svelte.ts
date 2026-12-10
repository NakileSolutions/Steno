// Import of an audio or video recording as a meeting: the file is picked (system dialog in the
// app, a path typed elsewhere) or dropped on the Meetings window, checked by the core, then the
// import window (`RecordingImportDialog`) asks for its title, date, project, confidentiality and
// context and follows its progress. The core runs one import at a time and keeps the last one,
// which this window picks up again when it is opened anew.
import { api, isTauri, onEvent } from './api';
import { toastError } from './ui.svelte';
import type { RecordingImport, RecordingPreview } from './types';

/** Extensions offered for import (as `inbound::recording::EXTENSIONS` in the core). */
export const RECORDING_EXTENSIONS = [
  'wav', 'wave', 'mp3', 'm4a', 'm4b', 'aac', 'mp4', 'm4v', 'mov', 'ogg', 'oga', 'opus', 'flac', 'aif', 'aiff', 'caf', 'webm', 'mkv',
];

/** Whether `path` names a recording Sténo imports (by its extension). */
export function isRecordingPath(path: string): boolean {
  const name = path.split(/[\\/]/).pop() ?? '';
  const dot = name.lastIndexOf('.');
  return dot > 0 && RECORDING_EXTENSIONS.includes(name.slice(dot + 1).toLowerCase());
}

export const recordings = $state<{
  /** The window is open. */
  open: boolean;
  /** The file chosen, once the core has checked it. */
  preview: RecordingPreview | null;
  /** Outside the app: no file dialog, the window asks for the path. */
  askPath: boolean;
  /** The import in progress, or the last one. */
  current: RecordingImport | null;
  /** A file is being dragged over the window (app). */
  dragging: boolean;
}>({ open: false, preview: null, askPath: false, current: null, dragging: false });

/** Opens the import window on the file at `path` once the core has checked it. */
export async function openRecordingPath(path: string): Promise<void> {
  try {
    recordings.preview = await api.inspectRecording(path);
    recordings.askPath = false;
    recordings.open = true;
  } catch (e) {
    toastError(e);
  }
}

/** « Import a recording… »: the system's file dialog in the app; elsewhere, the window asks for a path. */
export async function pickRecording(): Promise<void> {
  if (recordings.current?.state === 'running') {
    recordings.open = true;
    return;
  }
  const path = isTauri ? await api.pickRecording().catch((e) => (toastError(e), null)) : null;
  if (path) return openRecordingPath(path);
  if (!isTauri) {
    recordings.preview = null;
    recordings.askPath = true;
    recordings.open = true;
  }
}

export function closeRecordingImport(): void {
  recordings.open = false;
  recordings.preview = null;
  recordings.askPath = false;
}

/** Keeps the import's state up to date (`steno://recording-import`). Returns the unsubscribe function. */
export function initRecordingImport(): () => void {
  const un = onEvent('steno://recording-import', (r) => {
    recordings.current = r;
  });
  void api.recordingImport().then((r) => {
    // An import started before this window was (re)created: it is shown again while it runs.
    if (r && !recordings.current) recordings.current = r;
    if (r?.state === 'running') recordings.open = true;
  }).catch(() => {});
  return un;
}

/**
 * App: files dropped on the window. A recording opens the import window (the first one when
 * several are dropped); `other` gets the other paths. Returns the unsubscribe function.
 */
export function initRecordingDrop(other: (paths: string[]) => void = () => {}): () => void {
  if (!isTauri) return () => {};
  let un: (() => void) | null = null;
  let stopped = false;
  void import('@tauri-apps/api/webview')
    .then(({ getCurrentWebview }) =>
      getCurrentWebview().onDragDropEvent((e) => {
        const p = e.payload;
        if (p.type === 'enter' || p.type === 'over') recordings.dragging = true;
        else if (p.type === 'leave') recordings.dragging = false;
        else if (p.type === 'drop') {
          recordings.dragging = false;
          const recording = p.paths.find(isRecordingPath);
          if (recording) void openRecordingPath(recording);
          const rest = p.paths.filter((x) => !isRecordingPath(x));
          if (rest.length) other(rest);
        }
      }),
    )
    .then((u) => {
      if (stopped) u();
      else un = u;
    })
    .catch(() => {});
  return () => {
    stopped = true;
    un?.();
  };
}
