<script lang="ts">
  // Extracts of a meeting or of a project (issue #947): each one's title or times, its first
  // sentences, a link to the transcript at its first sentence, and its menu (copy, save, share as a
  // Sténo file, export the audio when the meeting's is kept, rename, delete). Keyboard: the link and the menu button are Tab stops; the menu
  // follows the WAI-ARIA menu button pattern.
  import type { Extract, Meeting, MeetingAudio } from '../types';
  import { href } from '../router.svelte';
  import { dayLabel } from '../format';
  import { t, tn } from '../i18n.svelte';
  import { extractLabel, extractMenu, extractRoute, extractTimes, sentenceSpeaker } from '../extracts';
  import Menu from './Menu.svelte';
  import Icon from './Icon.svelte';

  let {
    extracts,
    showMeeting = false,
    meeting,
    audioOf,
    onchanged,
  }: {
    extracts: Extract[];
    /** On a project page: each extract names its meeting. */
    showMeeting?: boolean;
    /** The meeting of every extract, on a meeting page (says why one cannot be shared). */
    meeting?: Pick<Meeting, 'confidential' | 'status'>;
    /** The kept audio of a meeting (D-004), when known: an extract's audio can be exported from it. */
    audioOf?: (meetingId: string) => MeetingAudio | null;
    onchanged: () => void;
  } = $props();

  /** Sentences shown under an extract's title; the others are in the transcript. */
  const PREVIEW = 2;

  /** Its meeting and day (on a project page), its times (when its title does not already say them), its size. */
  function meta(e: Extract): string {
    const parts = showMeeting ? [e.meeting_title ?? t('Réunion sans titre'), dayLabel(e.meeting_started_at)] : [];
    if (e.title || showMeeting) parts.push(extractTimes(e));
    parts.push(tn(e.sentences.length, '{n} phrase', '{n} phrases'));
    return parts.filter(Boolean).join(' · ');
  }
</script>

<ul class="extracts" aria-label={t('Extraits')}>
  {#each extracts as e (e.id)}
    <li class="extract" data-extract={e.id}>
      <div class="head row">
        <span class="ic" aria-hidden="true"><Icon name="flag" size={13} /></span>
        <a class="title grow ellipsis" href={href(extractRoute(e))} title={t('Ouvrir dans la transcription')}>{extractLabel(e)}</a>
        <Menu icon="dots" items={extractMenu(e, onchanged, meeting, audioOf?.(e.meeting_id) ?? null)} title={t('Actions sur l’extrait « {name} »', { name: extractLabel(e) })} />
      </div>
      <p class="meta faint small tnum">{meta(e)}</p>
      {#if e.sentences.length}
        <blockquote class="quote small">
          {#each e.sentences.slice(0, PREVIEW) as s (s.segment_id)}
            <p><span class="who">{sentenceSpeaker(s)}</span>{' '}{s.text}</p>
          {/each}
          {#if e.sentences.length > PREVIEW}<p class="faint">{t('… et {n} de plus', { n: e.sentences.length - PREVIEW })}</p>{/if}
        </blockquote>
      {:else}
        <p class="faint small">{t('Ce passage n’est plus dans la transcription.')}</p>
      {/if}
    </li>
  {/each}
</ul>

<style>
  .extracts { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 10px; }
  .extract { padding: 10px 12px; border: 1px solid var(--line); border-radius: 12px; background: var(--surface); display: flex; flex-direction: column; gap: 4px; min-width: 0; }
  .head { gap: 8px; min-width: 0; }
  .ic { color: var(--accent-text); display: inline-flex; }
  .title { font-weight: 600; color: var(--text); text-decoration: none; min-width: 0; }
  .title:hover { text-decoration: underline; }
  .meta { margin: 0; }
  .quote { margin: 2px 0 0; padding: 2px 0 2px 10px; border-left: 2px solid var(--line); color: var(--text-2); display: flex; flex-direction: column; gap: 2px; }
  .quote p { margin: 0; overflow-wrap: anywhere; }
  .who { font-weight: 600; color: var(--text); }
</style>
