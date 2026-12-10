// Kept meeting audio (D-004): the meeting page's player, and what asks it to play. A sentence of
// the transcript, or the source sentence of a decision or an action, plays from its time.

import type { MeetingAudio } from './types';

/**
 * Position in the kept audio of the moment `t` of the recording (the sentences' clock): `t` minus
 * the time cut before it (asides). A moment inside a cut plays from where the cut was. Same rule
 * as the core's `meeting_audio::audio_time`.
 */
export function audioTime(t: number, cuts: [number, number][]): number {
  let removed = 0;
  for (const [a, b] of cuts) removed += Math.max(0, Math.min(t, b) - a);
  return Math.max(0, t - removed);
}

/** Size on disk, for the meeting page (« 11,5 Mo »). */
export function audioSize(bytes: number, lang: string): string {
  const units = lang === 'en' ? ['B', 'KB', 'MB', 'GB'] : ['o', 'Ko', 'Mo', 'Go'];
  let v = bytes;
  let u = 0;
  while (v >= 1000 && u < units.length - 1) {
    v /= 1000;
    u++;
  }
  const n = new Intl.NumberFormat(lang === 'en' ? 'en' : 'fr', { maximumFractionDigits: u > 1 ? 1 : 0 }).format(v);
  return `${n} ${units[u]}`;
}

/** `m:ss` or `h:mm:ss`. */
export function clockTime(seconds: number): string {
  const s = Math.max(0, Math.floor(Number.isFinite(seconds) ? seconds : 0));
  const h = Math.floor(s / 3600);
  const mm = Math.floor((s % 3600) / 60);
  const ss = String(s % 60).padStart(2, '0');
  return h ? `${h}:${String(mm).padStart(2, '0')}:${ss}` : `${mm}:${ss}`;
}

/** The meeting open in the main window, its kept audio, and the last "play from here" asked. */
export const player = $state<{ audio: MeetingAudio | null; ask: { t: number; n: number } | null }>({ audio: null, ask: null });

/** Whether a sentence of the open meeting can be played (its audio is kept, not an aside). */
export function canPlay(meetingId: string, t0: number | null, isPrivate = false, segmentId?: number): boolean {
  return player.audio?.meeting_id === meetingId && player.audio.state === 'kept' && t0 != null && !isPrivate && !hasNoAudio(meetingId, segmentId);
}

/**
 * A sentence of the open meeting, whose audio is kept, that the audio has nothing for: merged from
 * a received `.steno` file. Playing the audio at its time would play someone else's speech.
 */
export function hasNoAudio(meetingId: string, segmentId: number | undefined): boolean {
  return segmentId != null && player.audio?.meeting_id === meetingId && player.audio.state === 'kept' && player.audio.no_audio.includes(segmentId);
}

/** Plays the open meeting's audio from the moment `t0` of the recording. */
export function playFrom(t0: number) {
  player.ask = { t: t0, n: (player.ask?.n ?? 0) + 1 };
}
