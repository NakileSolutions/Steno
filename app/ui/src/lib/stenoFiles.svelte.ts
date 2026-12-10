// `.steno` files (docs/contracts.md §5, ".steno files"): sharing a meeting or a whole project (the
// save window in the app, a download elsewhere) and opening a file (picked in the page, or received
// from the OS: double-click, "Open with"). Every way in leads to the same flow: the file is
// inspected, then
//  - a project file: its confirmation window shows the project, its meetings (those already here
//    marked) and where they go; nothing is imported without a click;
//  - a meeting already here (or merged into one of the user's), not newer: its meeting opens, no window;
//  - a newer export of a meeting imported (or merged) before: its meeting opens and offers the update
//    (for a merged file, merging its new content);
//  - a new meeting: the confirmation window shows what it holds, and offers a new meeting or a merge
//    into an existing one (the meeting at the same time preselected); nothing is written without a click.
// A file protected by a password is first refused by the core with the code `password_required`:
// the password window asks for it (the core's refusal of a wrong one is shown there, the user may
// try again or cancel), then the flow above goes on. The password is never stored nor logged: it
// stays with the file only until the confirmation window, or the update banner, is closed.
//
// Several meetings or projects shared at once travel as a `.zip` of `.steno` files: the selection
// bar of the lists opens the share window for them, and a `.zip` picked in "Open a Sténo file…"
// always leads to its own confirmation window (every file it holds, imported in one click; never
// merged). The OS never hands Sténo a `.zip`: the system's archive tool keeps them.

import { api, fileBase64, isTauri, onEvent } from './api';
import { PASSWORD_REQUIRED, apiError, errorCode } from './errors';
import { navigate } from './router.svelte';
import { downloadBase64, toastError } from './ui.svelte';
import { t, tn } from './i18n.svelte';
import type { ArchivePreview, Extract, Meeting, MergeOutcome, Project, SelectionShare, ShareSelection, SharePreview } from './types';
import type { MenuItem } from './components/Menu.svelte';

/**
 * Largest `.steno` file (the core's bound, `MAX_INPUT_BYTES`): 32 MiB, plus the 77 bytes a
 * password adds (header and tag). A bigger one is refused before it is read.
 */
export const MAX_FILE_BYTES = 32 * 1024 * 1024 + 77;

/** Largest archive of `.steno` files (the core's bound, `MAX_ARCHIVE_BYTES`): 32 MiB. */
export const MAX_ARCHIVE_BYTES = 32 * 1024 * 1024;

/** Fewest and most characters of a password (the core's bounds). */
export const MIN_PASSWORD_CHARS = 8;
export const MAX_PASSWORD_CHARS = 1024;

/**
 * A file read and inspected: its content (base64, as read: still protected), imported exactly as
 * previewed, with the password it was opened with, if it is protected.
 */
export type ReceivedFile = { data: string; preview: SharePreview; password?: string };

/** What the project share window needs of a project. */
export type SharedProjectRef = Pick<Project, 'id' | 'name' | 'confidential'>;

/** An archive read and inspected: its content (base64, as read), imported as previewed, with its password. */
export type ReceivedArchive = { data: string; preview: ArchivePreview; password?: string };

/** Meetings or projects checked in their list, to share at once; `names`: by id, for the window. */
export type SelectionShareRequest = { selection: ShareSelection; names: Record<string, string> };

export const stenoFiles = $state<{
  /** Meeting whose share window is open. */
  share: Meeting | null;
  /** Project whose share window is open. */
  shareProject: SharedProjectRef | null;
  /** Meetings or projects whose share window is open (one archive for all). */
  shareSelection: SelectionShareRequest | null;
  /** Extract whose share window is open (a `.steno` file of its own). */
  shareExtract: Extract | null;
  /** New meeting waiting for the confirmation window. */
  pending: ReceivedFile | null;
  /** Project file waiting for its confirmation window. */
  pendingProject: ReceivedFile | null;
  /** Archive of `.steno` files waiting for its confirmation window. */
  pendingArchive: ReceivedArchive | null;
  /** Newer export of an imported meeting, offered on that meeting's page. */
  update: (ReceivedFile & { meetingId: string }) | null;
  /** A protected file waiting for its password (the password window is open): the core's last refusal. */
  locked: { error: string | null } | null;
}>({
  share: null, shareProject: null, shareSelection: null, shareExtract: null, pending: null, pendingProject: null, pendingArchive: null, update: null, locked: null,
});

/** What a merge added, as the core counts it, and whether a new summary is coming. */
export function mergedMessage(out: MergeOutcome): string {
  const text = t('Réunion fusionnée : {sentences} ({skipped}) ; {actions}, {decisions} et {links} ajoutés.', {
    sentences: tn(out.sentences_added, '{n} phrase ajoutée', '{n} phrases ajoutées'),
    skipped: tn(out.sentences_skipped_as_duplicates, '{n} déjà présente', '{n} déjà présentes'),
    actions: tn(out.actions_added, '{n} action', '{n} actions'),
    decisions: tn(out.decisions_added, '{n} décision', '{n} décisions'),
    links: tn(out.refs_added, '{n} lien', '{n} liens'),
  });
  return out.summary_queued ? `${text} ${t('Un nouveau compte rendu est en préparation.')}` : text;
}

/** Characters of a text, as the core counts them (Unicode scalar values). */
export function chars(s: string): number {
  return [...s].length;
}

/** Why the password typed in the share window cannot be used, or `null`. */
export function passwordProblem(password: string, confirmation: string): string | null {
  if (chars(password) < MIN_PASSWORD_CHARS) return t('Au moins 8 caractères.');
  if (chars(password) > MAX_PASSWORD_CHARS) return t('Au plus 1024 caractères.');
  if (password !== confirmation) return t('Les mots de passe ne correspondent pas.');
  return null;
}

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
 * Saves the meeting as a `.steno` file, protected by `password` when one is given. In the app: the
 * "Save as…" window, then the core writes the file (the path, or `null` if cancelled). Elsewhere: a
 * download.
 */
export async function saveMeetingFile(m: Meeting, transcript: boolean, password?: string): Promise<string | null> {
  if (isTauri) return password ? api.saveMeetingFile(m.id, transcript, password) : api.saveMeetingFile(m.id, transcript);
  const data = password ? await api.exportMeetingFile(m.id, transcript, password) : await api.exportMeetingFile(m.id, transcript);
  const name = `${m.id}.steno`;
  downloadBase64(name, data, 'application/x-steno');
  return name;
}

/** Why the project cannot be shared (the core refuses it too), or `null`. */
export function projectShareBlocked(p: Pick<Project, 'confidential'>): string | null {
  return p.confidential ? t('Projet confidentiel : partage impossible.') : null;
}

/** Opens the project share window for a project that can be shared. */
export function askShareProject(p: SharedProjectRef): void {
  if (!projectShareBlocked(p)) stenoFiles.shareProject = { id: p.id, name: p.name, confidential: p.confidential };
}

/** The "Share the project" entry of the project's menu: unavailable, with the reason, for a confidential project. */
export function projectShareItem(p: SharedProjectRef): MenuItem {
  const blocked = projectShareBlocked(p);
  return {
    label: t('Partager le projet (fichier Sténo)…'),
    icon: 'share',
    action: () => askShareProject(p),
    disabled: !!blocked,
    title: blocked ?? t('Pour une personne qui utilise Sténo : elle retrouve le projet et ses réunions non confidentielles.'),
  };
}

/** Name of a project's downloaded file, as the core names it: lowercase ASCII words joined by `-`. */
export function projectFileName(p: Pick<Project, 'id' | 'name'>): string {
  const slug = p.name.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '')
    .slice(0, 40).replace(/-+$/, '');
  return `${slug || `projet-${p.id}`}.steno`;
}

/**
 * Saves the project as a `.steno` file, protected by `password` when one is given. In the app: the
 * "Save as…" window, then the core writes the file (the path, or `null` if cancelled). Elsewhere: a
 * download.
 */
export async function saveProjectFile(p: SharedProjectRef, transcript: boolean, password?: string): Promise<string | null> {
  if (isTauri) return password ? api.saveProjectFile(p.id, transcript, password) : api.saveProjectFile(p.id, transcript);
  const file = password ? await api.exportProjectFile(p.id, transcript, password) : await api.exportProjectFile(p.id, transcript);
  const name = projectFileName(p);
  downloadBase64(name, file.data, 'application/x-steno');
  return name;
}

/** Opens the share window for meetings (or projects) checked in their list: one archive for all. */
export function askShareSelection(selection: ShareSelection, names: Record<string, string>): void {
  const count = 'meetingIds' in selection ? selection.meetingIds.length : selection.projectIds.length;
  if (count) stenoFiles.shareSelection = { selection, names };
}

/**
 * Saves the archive of a selection: one `.steno` file per meeting (or per project), each protected
 * by `password` when one is given. In the app: the "Save as…" window, then the core writes it
 * (where, and what it holds; `null` if cancelled). Elsewhere: a download.
 */
export async function saveSelectionArchive(
  selection: ShareSelection,
  transcript: boolean,
  password?: string,
): Promise<{ where: string; share: SelectionShare } | null> {
  if (isTauri) {
    const saved = password ? await api.saveSelectionArchive(selection, transcript, password) : await api.saveSelectionArchive(selection, transcript);
    return saved && { where: saved.path, share: saved };
  }
  const archive = password ? await api.exportSelectionArchive(selection, transcript, password) : await api.exportSelectionArchive(selection, transcript);
  downloadBase64(archive.name, archive.data, 'application/zip');
  return { where: archive.name, share: archive };
}

/** The file is an archive of `.steno` files, by its name. */
export function isArchiveName(name: string): boolean {
  return /\.zip$/i.test(name);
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
  const project = file.preview.kind === 'project';
  const existing = project ? null : file.preview.existing;
  if (existing) {
    if (existing.newer) stenoFiles.update = { ...file, meetingId: existing.meeting_id };
    navigate(`/meetings/${existing.meeting_id}`);
    return;
  }
  await new Promise<void>((resolve) => {
    closed = resolve;
    if (project) stenoFiles.pendingProject = file;
    else stenoFiles.pending = file;
  });
}

/** An archive once inspected: its confirmation window, always. Resolves when it is closed. */
function routeArchive(archive: ReceivedArchive): Promise<void> {
  return new Promise<void>((resolve) => {
    closed = resolve;
    stenoFiles.pendingArchive = archive;
  });
}

/** Closes the confirmation window (imported or cancelled); the next file, if any, follows. */
export function closeImport(): void {
  stenoFiles.pending = null;
  stenoFiles.pendingProject = null;
  stenoFiles.pendingArchive = null;
  const done = closed;
  closed = null;
  done?.();
}

// The protected file (or archive) waiting in the password window: how to read it with a password,
// and what to do once it is read (`null`: cancelled).
let unlocking: { read: (password: string) => Promise<unknown>; done: (file: unknown) => void } | null = null;

/**
 * Reads a file with `read`: first without a password; when the core answers that it is protected
 * (`password_required`), asks for its password in the password window until it opens or the user
 * cancels (`null`). Any other refusal is passed on.
 */
async function withPassword<T>(read: (password?: string) => Promise<T>): Promise<T | null> {
  try {
    return await read();
  } catch (e) {
    if (errorCode(e) !== PASSWORD_REQUIRED) throw e;
  }
  return new Promise<T | null>((done) => {
    unlocking = { read, done: (file) => done(file as T | null) };
    stenoFiles.locked = { error: null };
  });
}

/**
 * The password typed in the password window: the file opens and its flow goes on, or the core's
 * refusal (a wrong password or a damaged file) is shown in the window, where the user may try again.
 */
export async function submitPassword(password: string): Promise<void> {
  const current = unlocking;
  if (!current) return;
  try {
    const file = await current.read(password);
    if (unlocking !== current) return;
    unlocking = null;
    stenoFiles.locked = null;
    current.done(file);
  } catch (e) {
    if (unlocking === current) stenoFiles.locked = { error: apiError(e).message };
  }
}

/** Cancel in the password window: the file is not opened. */
export function cancelPassword(): void {
  const current = unlocking;
  unlocking = null;
  stenoFiles.locked = null;
  current?.done(null);
}

/**
 * A file picked in the page (read here as base64, checked by the core): a `.steno` file, or an
 * archive of them (`.zip`, by its name).
 */
export function openStenoBlob(file: Blob): Promise<void> {
  if (file instanceof File && isArchiveName(file.name)) return openArchiveBlob(file);
  return enqueue(async () => {
    if (file.size > MAX_FILE_BYTES) throw new Error(t('Fichier Sténo trop volumineux (plus de 32 Mo).'));
    const data = await fileBase64(file);
    const received = await withPassword(async (password) =>
      password ? { data, preview: await api.inspectMeetingFile(data, password), password } : { data, preview: await api.inspectMeetingFile(data) },
    );
    if (received) await route(received);
  });
}

/** An archive of `.steno` files picked in the page: what it holds, then its confirmation window. */
function openArchiveBlob(file: Blob): Promise<void> {
  return enqueue(async () => {
    if (file.size > MAX_ARCHIVE_BYTES) throw new Error(t('Archive trop volumineuse (plus de 32 Mo).'));
    const data = await fileBase64(file);
    const received = await withPassword<ReceivedArchive>(async (password) =>
      password ? { data, preview: await api.inspectArchive(data, password), password } : { data, preview: await api.inspectArchive(data) },
    );
    if (received) await routeArchive(received);
  });
}

/** A file received from the OS: the core reads it from its path (bounded) and inspects it. */
export function openStenoPath(path: string): Promise<void> {
  return enqueue(async () => {
    const received = await withPassword(async (password) =>
      password ? { ...(await api.openMeetingFile(path, password)), password } : api.openMeetingFile(path),
    );
    if (received) await route(received);
  });
}

/** "Open a Sténo file…": the file picker, filtered on `.steno` and archives of them (`.zip`). */
export function pickStenoFile(): void {
  const input = document.createElement('input');
  input.type = 'file';
  input.accept = '.steno,.zip';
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
