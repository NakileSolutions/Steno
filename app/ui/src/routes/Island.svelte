<script lang="ts">
  // Island at the top centre of the screen while listening (macOS, #535): a small waveform and
  // the elapsed time; on hover (the app sends `steno://island`), the last sentences, Stop and
  // Ask, and a quick-add line for the meeting's notes with "mark this moment" (#944). Clicking the
  // sentences opens the live transcript in the main window. No text during an
  // aside or for a confidential meeting: the island is visible to anyone the screen is shared
  // with.
  import { onMount } from 'svelte';
  import { slide } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
  import { api, isTauri, onEvent, openMain } from '../lib/api';
  import { live, clock, STATE_LABEL } from '../lib/live.svelte';
  import { capabilities } from '../lib/capabilities.svelte';
  import { clockDuration } from '../lib/format';
  import { plainText } from '../lib/markdown';
  import type { Request, Segment } from '../lib/types';
  import Waveform from '../lib/components/Waveform.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import { t } from '../lib/i18n.svelte';
  import { router } from '../lib/router.svelte';
  import { parseNotch } from '../lib/notch';

  /** Sentences shown on hover. */
  const SHOWN = 3;
  /** Sentences kept to replace the shown ones when one turns out to be an echo or is deleted. */
  const KEPT = 20;

  const s = $derived(live.s);
  const m = $derived(s.meeting);
  const paused = $derived(s.state === 'paused');
  /** Nothing of what is said is shown during an aside or for a confidential meeting. */
  const hidden = $derived(s.aside || !!m?.confidential);
  /** Questions need a cloud agent, and a confidential meeting makes no AI call. */
  const canAsk = $derived(!capabilities.local_only && !m?.confidential);
  const elapsed = $derived.by(() => {
    if (!m) return '0:00';
    return clockDuration(Math.max(0, Math.round((clock.now - new Date(m.started_at).getTime()) / 1000)));
  });

  let expanded = $state(false);
  /** The sentences and buttons unfold and fold back with a fade, unless the system asks for less motion. */
  const reduceMotion = typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;
  function unfold(node: Element) {
    if (reduceMotion) return { duration: 0 };
    const s = slide(node, { duration: 220, easing: cubicOut });
    return { ...s, css: (t: number, u: number) => `${s.css?.(t, u) ?? ''}opacity: ${t};` };
  }
  /** Camera notch the island merges with (points), or none: a pill below the menu bar. The
   * window opens with it in its address (`?notch=<width>x<height>`), then gets `steno://island`. */
  let notch = $state<{ width: number; height: number } | null>(parseNotch(router.route.query.notch));
  let segments = $state<Segment[]>([]);
  let query = $state('');
  let asked = $state<Request | null>(null);
  let error = $state('');
  let noteText = $state('');
  /** Short confirmation of the last note or marked moment (no text of the meeting). */
  let noted = $state('');

  const lines = $derived(hidden ? [] : segments.filter((x) => !x.is_echo && !x.private).slice(-SHOWN));

  /** Keeps the meeting's public sentences in time order, at most `KEPT`. */
  function keep(list: Segment[]): Segment[] {
    return list
      .filter((x) => !x.private)
      .sort((a, b) => (a.t0 ?? 0) - (b.t0 ?? 0) || a.id - b.id)
      .slice(-KEPT);
  }

  let loadedFor: string | null = null;
  $effect(() => {
    const id = m?.id ?? null;
    if (id === loadedFor) return;
    loadedFor = id;
    segments = [];
    asked = null;
    if (!id) return;
    api
      .getTranscript(id, false)
      .then((segs) => {
        if (loadedFor === id) segments = keep([...segs, ...segments.filter((x) => !segs.some((y) => y.id === x.id))]);
      })
      .catch(() => {});
  });

  onMount(() => {
    const offs = [
      onEvent('steno://island', (p) => {
        expanded = p.expanded;
        notch = p.notch ?? null;
      }),
      onEvent('steno://segment', (seg) => {
        if (seg.meeting_id !== m?.id) return;
        segments = keep([...segments.filter((x) => x.id !== seg.id), seg]);
      }),
      onEvent('steno://segment_deleted', ({ meeting_id, id }) => {
        if (meeting_id === m?.id) segments = segments.filter((x) => x.id !== id);
      }),
      onEvent('steno://request', (r) => {
        if (asked && r.id === asked.id) asked = r;
      }),
    ];
    return () => offs.forEach((off) => off());
  });

  async function stop() {
    error = '';
    try {
      await api.stopMeeting();
    } catch (e) {
      error = String(e);
    }
  }

  async function ask(e: SubmitEvent) {
    e.preventDefault();
    const q = query.trim();
    if (!q || !m) return;
    error = '';
    try {
      asked = await api.ask(q, m.id);
      query = '';
    } catch (err) {
      error = String(err);
    }
  }

  /** Adds the line to the live meeting's notes (placed on the transcript by the core). */
  async function addNote(e: SubmitEvent) {
    e.preventDefault();
    const text = noteText.trim();
    if (!text || !m) return;
    error = '';
    try {
      await api.addNote(m.id, text);
      noteText = '';
      noted = t('Ajouté aux notes de la réunion.');
    } catch (err) {
      error = String(err);
    }
  }

  async function mark() {
    error = '';
    try {
      const n = await api.markMoment();
      noted = t('Moment marqué dans les notes.') + (n.private ? ` ${t('(aparté : hors du compte rendu)')}` : '');
    } catch (err) {
      error = String(err);
    }
  }

  // Outside the app (mock UI, tests), the hover comes from the page itself.
  const hover = (on: boolean) => {
    if (!isTauri) expanded = on;
  };
</script>

<div
  class="island"
  class:expanded
  class:notched={!!notch}
  style:--notch-w={notch ? `${notch.width}px` : null}
  style:--notch-h={notch ? `${notch.height}px` : null}
  role="status"
  aria-label={t('Sténo : {state}', { state: t(STATE_LABEL[s.state]) })}
  onmouseenter={() => hover(true)}
  onmouseleave={() => hover(false)}
>
  <div class="bar">
    <span class="ear left">
      <span class="dot" class:paused aria-hidden="true"></span>
      <span class="wave"><Waveform me={s.levels.me} them={s.levels.them} active={!paused} bars={notch ? 14 : 36} height={notch ? 14 : 16} /></span>
    </span>
    <!-- The camera sits here when the island merges with the notch: nothing is drawn under it. -->
    {#if notch}<span class="camera" aria-hidden="true"></span>{/if}
    <span class="ear right"><span class="time tnum">{paused ? t(STATE_LABEL.paused) : elapsed}</span></span>
  </div>

  {#if expanded}
    <div class="more" transition:unfold>
      <!-- The text opens the live transcript in the main window (which then hides the island). -->
      <button class="open" type="button" title={t('Ouvrir la transcription en direct')} onclick={() => openMain('/live')}>
        {#if hidden}
          <span class="note">{s.aside ? t('Aparté : rien de ce qui est dit n’est affiché.') : t('Réunion confidentielle : rien de ce qui est dit n’est affiché.')}</span>
        {:else if lines.length}
          {#each lines as seg (seg.id)}
            <span class="line"><span class="who">{seg.speaker}</span> {seg.text}</span>
          {/each}
        {:else}
          <span class="note">{t('Les dernières phrases s’afficheront ici.')}</span>
        {/if}
      </button>

      {#if asked}
        <p class="answer" class:pending={asked.status !== 'done'}>
          {asked.status === 'done' ? plainText(asked.summary || asked.answer_md) : asked.status === 'error' ? (asked.error ?? '') : t('Sténo cherche…')}
        </p>
      {/if}
      {#if error}<p class="answer error">{error}</p>{/if}
      {#if noted && !error}<p class="answer done" role="status">{noted}</p>{/if}

      <div class="actions">
        <form class="quick" onsubmit={addNote}>
          <input class="input" bind:value={noteText} oninput={() => (noted = '')} placeholder={t('Noter quelque chose…')} aria-label={t('Ajouter aux notes de la réunion')} />
        </form>
        <button class="mark" type="button" onclick={mark} title={t('Marquer ce moment')} aria-label={t('Marquer ce moment')}><Icon name="clock" size={13} /></button>
      </div>
      <div class="actions">
        {#if canAsk}
          <form class="ask" onsubmit={ask}>
            <input class="input" bind:value={query} placeholder={t('Demander à Sténo…')} aria-label={t('Demander à Sténo')} />
          </form>
        {/if}
        <button class="stop" onclick={stop}><Icon name="stop" size={12} />{t('Arrêter l’écoute')}</button>
      </div>
    </div>
  {/if}
</div>

<style>
  :global(html.island),
  :global(html.island body) {
    background: transparent;
    overflow: hidden;
  }
  .island {
    margin: 0 auto;
    width: 210px;
    min-height: 32px;
    border-radius: 16px;
    background: #000;
    color: #f1f2f7;
    box-shadow: 0 0 0 0.5px rgba(255, 255, 255, 0.08);
    overflow: hidden;
    transition:
      width 220ms var(--ease-out),
      border-radius 220ms var(--ease-out);
    font-size: 12px;
  }
  .island.expanded {
    width: 400px;
    border-radius: 20px;
  }
  /* Merged with the camera notch: flush with the top of the screen, the notch widened by two
     ears of --ear (EAR in app/src-tauri/src/island.rs), as high as the notch. */
  .island.notched {
    --ear: 72px;
    width: calc(var(--notch-w) + 2 * var(--ear));
    min-height: var(--notch-h);
    border-radius: 0 0 14px 14px;
    box-shadow: none;
  }
  .island.notched.expanded {
    width: 400px;
    border-radius: 0 0 22px 22px;
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 32px;
    padding: 0 12px;
  }
  .ear {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .ear.left {
    flex: 1;
  }
  .notched .bar {
    height: var(--notch-h);
    padding: 0;
    gap: 0;
    justify-content: center;
  }
  .notched .ear {
    flex: 0 0 var(--ear);
    padding: 0 10px;
    box-sizing: border-box;
  }
  .notched .ear.right {
    justify-content: flex-end;
  }
  .camera {
    flex: 0 0 var(--notch-w);
  }
  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: #ff5d62;
    flex: none;
  }
  .dot.paused {
    background: #8a8f9c;
  }
  .wave {
    flex: 1;
    min-width: 0;
    display: flex;
  }
  .time {
    flex: none;
    color: #d7d9e3;
  }
  .more {
    padding: 2px 14px 12px;
    display: grid;
    gap: 8px;
  }
  .open {
    all: unset;
    display: grid;
    gap: 4px;
    margin: -4px -6px;
    padding: 4px 6px;
    border-radius: 8px;
    cursor: pointer;
  }
  .open:hover {
    background: #15171d;
  }
  .open:focus-visible {
    outline: 2px solid var(--focus);
    outline-offset: 0;
  }
  .line {
    line-height: 1.35;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .who {
    color: #8f99ff;
    font-weight: 600;
  }
  .note,
  .answer {
    margin: 0;
    color: #a9adb8;
    line-height: 1.35;
  }
  .answer {
    color: #e6e8f0;
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .answer.pending {
    color: #a9adb8;
  }
  .answer.error {
    color: #ff8a8d;
  }
  .answer.done {
    color: #a9adb8;
  }
  .mark {
    all: unset;
    display: inline-grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border-radius: 14px;
    background: #1b1d24;
    color: #f1f2f7;
    cursor: pointer;
  }
  .mark:hover {
    background: #2c2f3a;
  }
  .mark:focus-visible {
    outline: 2px solid var(--focus);
    outline-offset: 2px;
  }
  .actions {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .ask,
  .quick {
    flex: 1;
    min-width: 0;
  }
  .ask .input,
  .quick .input {
    width: 100%;
    height: 28px;
    font-size: 12px;
    background: #1b1d24;
    color: #f1f2f7;
    border-color: #2c2f3a;
  }
  .stop {
    all: unset;
    margin-left: auto;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 12px;
    border-radius: 14px;
    background: #ff5d62;
    color: #fff;
    font-weight: 600;
    cursor: pointer;
  }
  .stop:focus-visible {
    outline: 2px solid var(--focus);
    outline-offset: 2px;
  }
</style>
