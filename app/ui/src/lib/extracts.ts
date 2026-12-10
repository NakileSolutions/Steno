// Extracts of a meeting (issue #947, docs/contracts.md §5): a passage of the transcript, or the
// passage around a marked moment, saved to keep or pass on. Nothing leaves the computer by
// itself: the user copies an extract, or saves it as a text, Markdown or `.steno` file and hands
// it to whom they like. When its meeting's audio is kept (D-004), the user may also export the
// passage's audio, in the app only: never in the `.steno` file, never through the API.

import { api, isHttp, isTauri } from './api';
import type { Extract, Meeting, MeetingAudio } from './types';
import type { MenuItem } from './components/Menu.svelte';
import { confirmDialog, copyText, downloadBase64, downloadText, promptDialog, slug, toast, toastError } from './ui.svelte';
import { offset } from './format';
import { t } from './i18n.svelte';
import { speakerName } from './components/speakers';
import { shareBlocked, stenoFiles } from './stenoFiles.svelte';

/** Most characters of an extract's title or comment (the core's bound). */
export const MAX_EXTRACT_TITLE = 500;

/** The clock time of a point of the meeting: its start plus `t` seconds (`10:42`), or `''`. */
function clockAt(e: Pick<Extract, 'meeting_started_at'>, t: number | null): string {
  if (t == null) return '';
  const d = new Date(new Date(e.meeting_started_at).getTime() + t * 1000);
  if (Number.isNaN(d.getTime())) return '';
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
}

/** The clock times of the passage, « 10:42–10:44 », or `''` without times. */
export function extractTimes(e: Pick<Extract, 'meeting_started_at' | 't0' | 't1'>): string {
  const from = clockAt(e, e.t0);
  const to = clockAt(e, e.t1);
  if (!from) return '';
  return to && to !== from ? `${from}–${to}` : from;
}

/** The name an extract is shown under: its title, else « Extrait 10:42–10:44 ». */
export function extractLabel(e: Extract): string {
  if (e.title) return e.title;
  const times = extractTimes(e);
  return times ? t('Extrait {times}', { times }) : t('Extrait');
}

/** A sentence's speaker as the transcript shows it. */
export function sentenceSpeaker(s: Extract['sentences'][number]): string {
  return s.display_name ?? speakerName(s.speaker, []);
}

/** Where the extract starts on the meeting's timeline (`12:34`), for the meta line. */
export function extractOffset(e: Extract): string {
  return offset(e.t0);
}

/** The meeting page's transcript, opened at the extract's first sentence. */
export function extractRoute(e: Extract): string {
  const first = e.sentences[0];
  return `/meetings/${e.meeting_id}?tab=transcript${first ? `&segment=${first.segment_id}` : ''}`;
}

/** Saves the extract as text or Markdown: the "Save as…" window in the app, a download elsewhere. */
async function save(e: Extract, format: 'txt' | 'markdown'): Promise<void> {
  try {
    let where: string | null;
    if (isTauri) where = await api.saveExtract(e.id, format);
    else {
      const name = `${e.meeting_started_at.slice(0, 10)}-${slug(e.meeting_title ?? e.meeting_id)}-${slug(extractLabel(e), t('extrait'))}.${format === 'txt' ? 'txt' : 'md'}`;
      downloadText(name, await api.exportExtract(e.id, format), format === 'txt' ? 'text/plain' : 'text/markdown');
      where = name;
    }
    if (where) toast(t('Enregistré : {file}', { file: where.split(/[\\/]/).pop() ?? '' }));
  } catch (err) {
    toastError(err);
  }
}

async function copy(e: Extract, format: 'txt' | 'markdown'): Promise<void> {
  try {
    if (await copyText(await api.exportExtract(e.id, format))) toast(t('Extrait copié.'));
  } catch (err) {
    toastError(err);
  }
}

/**
 * Saves the extract as a `.steno` file, protected by `password` when one is given. In the app: the
 * "Save as…" window, then the core writes the file (the path, or `null` if cancelled). Elsewhere: a
 * download.
 */
export async function saveExtractFile(e: Extract, password?: string): Promise<string | null> {
  if (isTauri) return password ? api.saveExtractFile(e.id, password) : api.saveExtractFile(e.id);
  const data = password ? await api.exportExtractFile(e.id, password) : await api.exportExtractFile(e.id);
  const name = `${e.meeting_id}-${slug(extractLabel(e), t('extrait'))}.steno`;
  downloadBase64(name, data, 'application/x-steno');
  return name;
}

/**
 * Why the extract's audio cannot be exported, or `null` when it can: the meeting's audio must be
 * kept (never for a confidential meeting), and at least one of its sentences must have audio
 * (not merged from a received file). The audio is written by the app's "Save as…" window only.
 */
export function extractAudioBlocked(
  e: Extract,
  audio: MeetingAudio | null | undefined,
  meeting?: Pick<Meeting, 'confidential'>,
): string | null {
  if (isHttp) return t('Seulement dans l’application Sténo.');
  if (meeting?.confidential) return t('Réunion confidentielle : son audio n’est jamais conservé.');
  if (!audio || audio.meeting_id !== e.meeting_id || audio.state !== 'kept') return t('L’audio de cette réunion n’est pas conservé sur cet ordinateur.');
  if (!e.sentences.length) return t('Ce passage n’est plus dans la transcription.');
  if (e.sentences.every((s) => audio.no_audio.includes(s.segment_id))) return t('Aucune phrase de cet extrait n’a d’audio sur cet ordinateur.');
  return null;
}

/** Extension of the kept audio's format, as the exported file will have it. */
export function audioExtension(audio: MeetingAudio | null | undefined): string {
  if (audio?.mime === 'audio/mp4') return '.m4a';
  if (audio?.mime === 'audio/ogg') return '.ogg';
  return audio?.mime === 'audio/wav' ? '.wav' : '';
}

/** Exports the extract's audio: the app's "Save as…" window, then the core cuts it from the kept audio. */
async function saveAudio(e: Extract): Promise<void> {
  try {
    const where = await api.saveExtractAudio(e.id);
    if (where) toast(t('Enregistré : {file}', { file: where.split(/[\\/]/).pop() ?? '' }));
  } catch (err) {
    toastError(err);
  }
}

/** Asks for a new title or comment; `onChanged` once saved. */
export async function renameExtract(e: Extract, onChanged: () => void): Promise<void> {
  const title = await promptDialog({
    title: t('Renommer l’extrait'),
    message: t('Un titre ou un commentaire d’une ligne (facultatif).'),
    value: e.title ?? '',
    label: t('Titre ou commentaire'),
  });
  if (title === null) return;
  try {
    await api.renameExtract(e.id, title);
    onChanged();
  } catch (err) {
    toastError(err);
  }
}

/** Deletes the extract after a confirmation (the transcript keeps its sentences); `onChanged` once done. */
export async function deleteExtract(e: Extract, onChanged: () => void): Promise<void> {
  const ok = await confirmDialog({
    title: t('Supprimer l’extrait ?'),
    message: t('« {name} » sera supprimé. La transcription garde ses phrases.', { name: extractLabel(e) }),
    confirm: t('Supprimer'),
    danger: true,
  });
  if (!ok) return;
  try {
    await api.deleteExtract(e.id);
    toast(t('Extrait supprimé.'));
    onChanged();
  } catch (err) {
    toastError(err);
  }
}

/**
 * The actions of an extract's menu: copy (text, Markdown), save (text, Markdown, `.steno`, audio),
 * rename, delete. `meeting`: its meeting when known, to say why it cannot be shared as a file.
 * `audio`: its meeting's kept audio, when known (otherwise the audio export says it is not kept).
 */
export function extractMenu(
  e: Extract,
  onChanged: () => void,
  meeting?: Pick<Meeting, 'confidential' | 'status'>,
  audio?: MeetingAudio | null,
): MenuItem[] {
  const blocked = meeting ? shareBlocked(meeting) : null;
  const empty = !e.sentences.length;
  const noAudio = extractAudioBlocked(e, audio, meeting);
  return [
    { label: t('Copier le texte'), icon: 'copy', action: () => copy(e, 'txt') },
    { label: t('Copier en Markdown'), icon: 'copy', action: () => copy(e, 'markdown') },
    { label: t('Enregistrer en texte…'), icon: 'download', hint: '.txt', action: () => save(e, 'txt'), separatorBefore: true },
    { label: t('Enregistrer en Markdown…'), icon: 'download', hint: '.md', action: () => save(e, 'markdown') },
    {
      label: t('Partager en fichier Sténo…'),
      icon: 'share',
      hint: '.steno',
      action: () => void (stenoFiles.shareExtract = e),
      disabled: !!blocked || empty,
      title: blocked ?? (empty ? t('Ce passage n’est plus dans la transcription.') : t('Pour une personne qui utilise Sténo : elle l’ouvre comme une courte réunion.')),
    },
    {
      label: t('Exporter l’audio…'),
      icon: 'speaker',
      hint: audioExtension(audio) || undefined,
      action: () => saveAudio(e),
      disabled: !!noAudio,
      title: noAudio ?? t('Le passage tel qu’il a été dit, depuis l’audio conservé sur cet ordinateur (sans les apartés).'),
    },
    { label: t('Renommer…'), icon: 'pencil', action: () => renameExtract(e, onChanged), separatorBefore: true },
    { label: t('Supprimer…'), icon: 'trash', action: () => deleteExtract(e, onChanged) },
  ];
}
