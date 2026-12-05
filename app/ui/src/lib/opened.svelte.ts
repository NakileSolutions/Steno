// Réunions récemment ouvertes (palette ⌘K, « Récemment ouvert »), mémorisées localement.
import { api, onEvent } from './api';
import { pushRecent } from './palette';

const KEY = 'steno.palette.recent';
/** What a meeting id can be (as `paths::valid_meeting_id` in the core): anything else names none. */
const MEETING_ID = /^[A-Za-z0-9_-]{1,128}$/;

function load(): string[] {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? '[]');
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string').slice(0, 8) : [];
  } catch {
    return [];
  }
}

export const opened = $state<{ ids: string[] }>({ ids: load() });

function save(): void {
  try {
    if (opened.ids.length) localStorage.setItem(KEY, JSON.stringify(opened.ids));
    else localStorage.removeItem(KEY);
  } catch {
    // Stockage indisponible : la liste vit le temps de la session.
  }
}

export function markOpened(id: string): void {
  if (opened.ids[0] === id) return;
  opened.ids = pushRecent(opened.ids, id);
  save();
}

/** Forgets these meetings. A meeting id holds its date and title: none stays once it is deleted. */
export function forgetOpened(ids: Iterable<string>): void {
  const gone = new Set(ids);
  const kept = opened.ids.filter((id) => !gone.has(id));
  if (kept.length === opened.ids.length) return;
  opened.ids = kept;
  save();
}

/** Forgets every meeting ("Delete all data"): nothing is left in `localStorage`. */
export function clearOpened(): void {
  opened.ids = [];
  save();
}

/**
 * Forgets the remembered meetings the core no longer has, however they went (deleted here, from
 * another window or a `steno serve` client, with their project, or by "Delete all data").
 * `preview_delete_meetings` deletes nothing and answers `not_found` for each unknown id; when the
 * core cannot be asked, the list is kept until the next change.
 */
async function prune(): Promise<void> {
  forgetOpened(opened.ids.filter((id) => !MEETING_ID.test(id)));
  if (!opened.ids.length) return;
  try {
    const out = await api.previewDeleteMeetings(opened.ids);
    forgetOpened(out.skipped.filter((s) => s.reason === 'not_found').map((s) => s.id));
  } catch {
    // Kept: only a meeting the core says it does not have is forgotten.
  }
}

let started = false;
/** Prunes the list now (it may come from before a deletion) and on every `steno://meetings`. */
export function initOpened(): void {
  if (started) return;
  started = true;
  void prune();
  onEvent('steno://meetings', () => void prune());
}
