// `.steno` files (docs/contracts.md §5, ".steno files"): sharing a meeting (the save window in
// the app, a download elsewhere) and opening a file (picked in the page, or received from the OS:
// double-click, "Open with"). Every way in leads to the same flow: the file is inspected, then
//  - already here, not newer: its meeting opens, no window;
//  - a newer export of a meeting imported before: its meeting opens and offers the update;
//  - new: the confirmation window shows what it holds; nothing is imported without a click.

import { api, fileBase64, isTauri, onEvent } from './api';
import { navigate } from './router.svelte';
import { downloadBase64, toastError } from './ui.svelte';
import { t } from './i18n.svelte';
import type { Meeting, SharePreview } from './types';
import type { MenuItem } from './components/Menu.svelte';

/** Largest `.steno` file (the core's bound): a bigger one is refused before it is read. */
export const MAX_FILE_BYTES = 32 * 1024 * 1024;

/** A file read and inspected: its content (base64), imported exactly as previewed. */
export type ReceivedFile = { data: string; preview: SharePreview };

export const stenoFiles = $state<{
  /** Meeting whose share window is open. */
  share: Meeting | null;
  /** New meeting waiting for the confirmation window. */
  pending: ReceivedFile | null;
  /** Newer export of an imported meeting, offered on that meeting's page. */
  update: (ReceivedFile & { meetingId: string }) | null;
}>({ share: null, pending: null, update: null });

/** Why the meeting cannot be shared (the core refuses it too), or `null`. */
export function shareBlocked(m: Pick<Meeting, 'confidential' | 'status'>): string | null {
  if (m.confidential) return t('Réunion confidentielle : partage impossible.');
  if (m.status === 'planned') return t('Cette réunion n’a pas encore eu lieu.');
  if (m.status === 'live') return t('La réunion est encore en cours.');
  return null;
}

/** Opens the share window ("Include the transcript?") for a meeting that can be shared. */
export function askShare(m: Meeting): void {
  if (!shareBlocked(m)) stenoFiles.share = m;
}

/** The "Share as a Sténo file" entry of an export menu: unavailable, with the reason, when the meeting cannot be shared. */
export function stenoShareItem(m: Meeting): MenuItem {
  const blocked = shareBlocked(m);
  return {
    label: t('Partager en fichier Sténo…'),
    icon: 'share',
    hint: '.steno',
    action: () => askShare(m),
    separatorBefore: true,
    disabled: !!blocked,
    title: blocked ?? t('Pour une personne qui utilise Sténo : elle l’ouvre et retrouve la réunion.'),
  };
}

/**
 * Saves the meeting as a `.steno` file. In the app: the "Save as…" window, then the core writes
 * the file (the path, or `null` if cancelled). Elsewhere: a download.
 */
export async function saveMeetingFile(m: Meeting, transcript: boolean): Promise<string | null> {
  if (isTauri) return api.saveMeetingFile(m.id, transcript);
  const data = await api.exportMeetingFile(m.id, transcript);
  const name = `${m.id}.steno`;
  downloadBase64(name, data, 'application/x-steno');
  return name;
}

// One file at a time: the next one waits until the confirmation window of the previous is closed.
let chain: Promise<void> = Promise.resolve();
let closed: (() => void) | null = null;

function enqueue(step: () => Promise<void>): Promise<void> {
  chain = chain.then(step).catch(toastError);
  return chain;
}

/** The flow of a file once inspected. Resolves when its confirmation window, if any, is closed. */
async function route(file: ReceivedFile): Promise<void> {
  const existing = file.preview.existing;
  if (existing) {
    if (existing.newer) stenoFiles.update = { ...file, meetingId: existing.meeting_id };
    navigate(`/meetings/${existing.meeting_id}`);
    return;
  }
  await new Promise<void>((resolve) => {
    closed = resolve;
    stenoFiles.pending = file;
  });
}

/** Closes the confirmation window (imported or cancelled); the next file, if any, follows. */
export function closeImport(): void {
  stenoFiles.pending = null;
  const done = closed;
  closed = null;
  done?.();
}

/** A file picked in the page (read here as base64, checked by the core). */
export function openStenoBlob(file: Blob): Promise<void> {
  return enqueue(async () => {
    if (file.size > MAX_FILE_BYTES) throw new Error(t('Fichier Sténo trop volumineux (plus de 32 Mo).'));
    const data = await fileBase64(file);
    await route({ data, preview: await api.inspectMeetingFile(data) });
  });
}

/** A file received from the OS: the core reads it from its path (bounded) and inspects it. */
export function openStenoPath(path: string): Promise<void> {
  return enqueue(async () => route(await api.openMeetingFile(path)));
}

/** "Open a Sténo file…": the file picker, filtered on `.steno`. */
export function pickStenoFile(): void {
  const input = document.createElement('input');
  input.type = 'file';
  input.accept = '.steno';
  input.hidden = true;
  input.addEventListener('change', () => {
    const file = input.files?.[0];
    input.remove();
    if (file) void openStenoBlob(file);
  });
  input.addEventListener('cancel', () => input.remove());
  document.body.appendChild(input);
  input.click();
}

/** Takes the files the OS asked the app to open and opens them, one after the other. */
export async function takeOpenedFiles(): Promise<void> {
  for (const path of await api.takeOpenedFiles()) void openStenoPath(path);
}

/**
 * App only: files received from the OS (`steno://opened-files`), and those that arrived before
 * the page was ready. Returns the unsubscribe function.
 */
export function initOpenedFiles(): () => void {
  if (!isTauri) return () => {};
  const un = onEvent('steno://opened-files', () => void takeOpenedFiles().catch(toastError));
  void takeOpenedFiles().catch(toastError);
  return un;
}
