<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import { api, onEvent, onResync } from '../../lib/api';
  import type { Extract, MeetingDetail, Segment } from '../../lib/types';
  import { offset, timeS } from '../../lib/format';
  import { insertChrono } from '../../lib/group';
  import { setQuery } from '../../lib/router.svelte';
  import { copyText, refocusList, scrollBehavior, slug, toast, toastError } from '../../lib/ui.svelte';
  import { saveExport, type ExportFormat } from '../../lib/exporting';
  import { stenoShareItem } from '../../lib/stenoFiles.svelte';
  import Menu, { type MenuItem } from '../../lib/components/Menu.svelte';
  import { initial, speakerColor, speakerName } from '../../lib/components/speakers';
  import Icon from '../../lib/components/Icon.svelte';
  import { t, tn } from '../../lib/i18n.svelte';
  import { SegmentDeletes } from '../../lib/segmentDeletes.svelte';
  import { transcriptLang } from '../../lib/contentLang.svelte';
  import { canPlay, hasNoAudio, playFrom, player } from '../../lib/audioPlayer.svelte';
  import ExtractList from '../../lib/components/ExtractList.svelte';
  import { MAX_EXTRACT_TITLE, extractLabel } from '../../lib/extracts';

  // `focusId`: the sentence to open at (`?segment=<id>`, a Search result).
  let { detail, focusId }: { detail: MeetingDetail; focusId?: string } = $props();
  const m = $derived(detail.meeting);
  // The id string, not `m.id`: the page replaces `detail` on every reload, and an effect reading
  // `m.id` would refetch the whole transcript each time.
  const meetingId = $derived(detail.meeting.id);

  // Raw (no deep proxy): thousands of sentences in a long meeting. Changed by reassigning it.
  let segments = $state.raw<Segment[]>([]);
  let showPrivate = $state(false);
  let loaded = $state(false);
  let editing = $state<{ label: string; key: string } | null>(null);
  let editValue = $state('');

  // Each request is numbered: a reply that comes back after a newer request (the switch was turned
  // while the first list was still on its way) is dropped, or the older list would replace the new one.
  let loadSeq = 0;
  async function load() {
    const mine = ++loadSeq;
    try {
      const list = await api.getTranscript(meetingId, showPrivate);
      if (mine !== loadSeq) return;
      segments = list;
      loaded = true;
    } catch (e) {
      if (mine === loadSeq) toastError(e);
    }
  }

  $effect(() => {
    void showPrivate;
    load();
  });

  // Extracts of this meeting (issue #947), listed above the transcript.
  let extracts = $state.raw<Extract[]>([]);
  async function loadExtracts() {
    try {
      extracts = (await api.listExtracts({ meetingId })) ?? [];
    } catch (e) {
      toastError(e);
    }
  }
  $effect(() => {
    void meetingId;
    untrack(() => void loadExtracts());
  });

  // "Choose a passage": each sentence gets a checkbox (never an aside's: it can never be in an
  // extract); Shift+click ticks every sentence since the last one ticked. Escape leaves the mode.
  let selecting = $state(false);
  let picked = $state<number[]>([]);
  let anchor = $state<number | null>(null);
  let extractTitle = $state('');
  let saving = $state(false);
  let selectButton: HTMLButtonElement | undefined = $state();
  const selectable = (s: Segment) => !s.private && !s.is_echo;
  const pickedCount = $derived(picked.filter((id) => visible.some((s) => s.id === id && selectable(s))).length);

  async function startSelecting() {
    selecting = true;
    picked = [];
    anchor = null;
    extractTitle = '';
    await tick();
    list?.querySelector<HTMLInputElement>('input[data-pick]')?.focus();
  }
  async function stopSelecting() {
    selecting = false;
    picked = [];
    anchor = null;
    await tick();
    selectButton?.focus();
  }
  function togglePick(index: number, shift: boolean) {
    const s = visible[index];
    if (!s || !selectable(s)) return;
    const on = !picked.includes(s.id);
    let ids = [s.id];
    if (shift && anchor !== null) {
      const [a, b] = anchor < index ? [anchor, index] : [index, anchor];
      ids = visible.slice(a, b + 1).filter(selectable).map((x) => x.id);
    }
    picked = on ? [...new Set([...picked, ...ids])] : picked.filter((id) => !ids.includes(id));
    anchor = index;
  }
  async function saveExtract() {
    const ids = picked.filter((id) => visible.some((s) => s.id === id && selectable(s)));
    if (!ids.length || saving) return;
    saving = true;
    try {
      const e = await api.createExtract(m.id, { segmentIds: ids }, extractTitle);
      toast(t('Extrait enregistré : {name}', { name: extractLabel(e) }));
      await loadExtracts();
      await stopSelecting();
    } catch (err) {
      toastError(err);
    } finally {
      saving = false;
    }
  }
  function selectionKey(e: KeyboardEvent) {
    if (e.key === 'Escape' && selecting) {
      e.preventDefault();
      e.stopPropagation();
      void stopSelecting();
    }
  }

  onMount(() => {
    const uns = [
      // An extract made, renamed or deleted elsewhere (the notes tab, another window).
      onEvent('steno://meetings', () => void loadExtracts()),
      onEvent('steno://segment', (s) => {
        if (s.meeting_id !== m.id || (s.private && !showPrivate)) return;
        const i = segments.findIndex((x) => x.id === s.id);
        const next = segments.slice();
        if (i >= 0) next[i] = s;
        else insertChrono(next, s);
        segments = next;
      }),
      onEvent('steno://segment_deleted', ({ meeting_id, id }) => {
        if (meeting_id === m.id) segments = segments.filter((x) => x.id !== id);
      }),
      // Sentences sent while the event stream was down were missed.
      onResync(() => {
        void load();
        void loadExtracts();
      }),
    ];
    return () => {
      uns.forEach((u) => u());
      deletes.flush();
    };
  });

  // A click on a sentence plays the kept audio from it, unless text is being selected or a button inside was used.
  function playSentence(e: MouseEvent, s: Segment) {
    if (!canPlay(meetingId, s.t0, s.private, s.id) || s.t0 == null) return;
    if ((e.target as HTMLElement).closest('button') || window.getSelection()?.toString()) return;
    playFrom(s.t0);
  }

  const baseName = $derived(`${m.started_at.slice(0, 10)}-${slug(m.title ?? m.id)}-transcription`);
  async function save(format: ExportFormat) {
    try {
      const where = await saveExport(m.id, format, baseName);
      if (where) toast(t('Enregistré : {file}', { file: where.split('/').pop() ?? '' }));
    } catch (e) {
      toastError(e);
    }
  }
  async function copyTranscript() {
    try {
      if (await copyText(await api.exportMeeting(m.id, 'txt'))) toast(t('Transcription copiée.'));
    } catch (e) {
      toastError(e);
    }
  }
  const exportItems: MenuItem[] = $derived([
    { label: t('Copier la transcription'), icon: 'copy', action: copyTranscript },
    { label: t('Enregistrer en texte…'), icon: 'download', hint: '.txt', action: () => save('txt'), separatorBefore: true },
    { label: t('Sous-titres SRT…'), icon: 'download', hint: '.srt', action: () => save('srt') },
    { label: t('Sous-titres WebVTT…'), icon: 'download', hint: '.vtt', action: () => save('vtt') },
    stenoShareItem(m),
  ]);

  /** Removes a sentence that was never said (transcription error), with a few seconds to undo. */
  const deletes = new SegmentDeletes();
  let privateSwitch: HTMLInputElement | undefined = $state();
  function removeSegment(id: number, index: number) {
    deletes.remove(id);
    // The focused button went with its sentence: focus the next sentence's, else the toolbar switch.
    void refocusList(list, '[data-remove]', index, privateSwitch);
  }

  const kept = $derived(segments.filter((s) => !deletes.hidden.has(s.id)));
  const visible = $derived(kept.filter((s) => !s.is_echo));
  const echoCount = $derived(kept.length - visible.length);
  const privateCount = $derived(kept.filter((s) => s.private).length);
  const labels = $derived([...new Set([...detail.speakers.map((s) => s.label), ...kept.map((s) => s.speaker)])]);

  // Opened at a sentence: once it is shown (the transcript loads after the tab), it is scrolled
  // into view, highlighted for a moment and given the focus (keyboard and screen reader users
  // land on it too). Done once per sentence, not again when the transcript reloads.
  let list: HTMLElement | undefined = $state();
  let flashed = $state<number | null>(null);
  let flashTimer: ReturnType<typeof setTimeout> | undefined;
  let revealed: string | undefined;
  $effect(() => {
    const id = focusId;
    if (!loaded || !id || id === revealed || !visible.some((s) => String(s.id) === id)) return;
    revealed = id;
    untrack(() => void reveal(Number(id)));
  });
  $effect(() => () => clearTimeout(flashTimer));

  async function reveal(id: number) {
    flashed = id;
    await tick();
    const el = list?.querySelector<HTMLElement>(`[data-segment="${id}"]`);
    if (!el) return;
    el.scrollIntoView({ block: 'center', behavior: scrollBehavior() });
    // Focusable by script only (not a Tab stop); it stays so, or the focus would be lost.
    el.tabIndex = -1;
    el.focus({ preventScroll: true });
    clearTimeout(flashTimer);
    flashTimer = setTimeout(() => (flashed = null), 2500);
  }

  async function startEdit(label: string, key: string) {
    editing = { label, key };
    editValue = detail.speakers.find((s) => s.label === label)?.display_name ?? '';
    await tick();
    document.getElementById('sp-edit')?.focus();
  }

  async function saveEdit() {
    if (!editing) return;
    const { label } = editing;
    const name = editValue.trim();
    editing = null;
    try {
      await api.renameSpeaker(m.id, label, name);
      const sp = detail.speakers.find((s) => s.label === label);
      if (sp) sp.display_name = name || null;
      else detail.speakers.push({ label, display_name: name || null });
    } catch (e) {
      toastError(e);
    }
  }

  /** Enter or Escape removes the field: put focus back on the speaker button, not on `<body>`. */
  async function refocus(key: string) {
    await tick();
    document.getElementById(`sp-btn-${key}`)?.focus();
  }

  function editKey(e: KeyboardEvent) {
    if (!editing) return;
    const { key } = editing;
    if (e.key === 'Enter') {
      e.preventDefault();
      saveEdit();
      refocus(key);
    } else if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      editing = null;
      refocus(key);
    }
  }
</script>

{#snippet speakerTag(label: string, key: string)}
  {#if editing?.key === key}
    <input
      id="sp-edit"
      class="sp-input"
      bind:value={editValue}
      onkeydown={editKey}
      onblur={saveEdit}
      placeholder={label}
      aria-label={t('Nom affiché pour {label}', { label })}
      style="--c: {speakerColor(label)}"
    />
  {:else}
    <button
      class="sp"
      style="--c: {speakerColor(label)}"
      id="sp-btn-{key}"
      onclick={() => startEdit(label, key)}
      aria-label={t('Renommer {name}', { name: speakerName(label, detail.speakers) })}
      title={label === 'Moi' ? t('Moi') : t('{label} — cliquer pour renommer', { label })}
    >
      {#if key.startsWith('bar-')}<span class="avatar mini" aria-hidden="true">{initial(speakerName(label, detail.speakers))}</span>{/if}
      {speakerName(label, detail.speakers)}
      {#if detail.speakers.find((s) => s.label === label)?.display_name}<span class="orig">{label}</span>{/if}
    </button>
  {/if}
{/snippet}

<div class="wrap">
  <div class="toolbar row wrap">
    <span class="label">{t('Intervenants')}</span>
    {#each labels as l (l)}
      {@render speakerTag(l, `bar-${l}`)}
    {/each}
    <span class="grow"></span>
    <label class="check small priv-toggle" title={t('Les phrases dites en aparté ne sont jamais envoyées à l’IA')}>
      <input class="switch" type="checkbox" role="switch" bind:this={privateSwitch} bind:checked={showPrivate} /> {t('Afficher les phrases privées')}{#if showPrivate && privateCount} ({privateCount}){/if}
    </label>
    <button
      class="btn ghost sm"
      bind:this={selectButton}
      onclick={() => (selecting ? stopSelecting() : startSelecting())}
      aria-pressed={selecting}
      disabled={m.confidential || !visible.some(selectable)}
      title={m.confidential ? t('Réunion confidentielle : pas d’extrait.') : t('Cocher des phrases pour les garder comme extrait (jamais les apartés)')}
    ><Icon name="flag" size={13} />{t('Choisir un passage')}</button>
    <Menu icon="share" items={exportItems} title={t('Exporter la transcription (apartés exclus)')} />
  </div>

  {#if extracts.length}
    <section class="extracts-sec" aria-labelledby="extracts-title">
      <h3 id="extracts-title" class="label">{t('Extraits')} <span class="faint tnum">{extracts.length}</span></h3>
      <ExtractList {extracts} meeting={m} audioOf={(id) => (player.audio?.meeting_id === id ? player.audio : null)} onchanged={loadExtracts} />
    </section>
  {/if}

  {#if !loaded}
    <div class="skel" aria-hidden="true">
      {#each [72, 54, 80, 40] as w, k (k)}<span class="skeleton" style="width: {w}%"></span>{/each}
    </div>
  {:else if !visible.length}
    <div class="empty"><Icon name="wave" size={22} stroke={1.5} /><p>{t('Aucune phrase transcrite.')}</p></div>
  {/if}

  <!-- svelte-ignore a11y_no_noninteractive_element_interactions (Escape leaves the selection from any checkbox of the list) -->
  <ol class="segs" class:selecting bind:this={list} onkeydown={selectionKey}>
    {#each visible as s, i (s.id)}
      {@const sameAsPrev = i > 0 && visible[i - 1].speaker === s.speaker && !visible[i - 1].private && !s.private}
      <li class="seg" class:cont={sameAsPrev} class:private={s.private} class:cmdseg={!!s.request_id} class:flash={flashed === s.id} data-segment={s.id} style="--c: {speakerColor(s.speaker)}">
        {#if canPlay(meetingId, s.t0, s.private, s.id)}
          <button class="ts play" onclick={() => s.t0 != null && playFrom(s.t0)} title={t('Écouter à partir d’ici ({offset} depuis le début)', { offset: offset(s.t0) })} aria-label={t('Écouter à partir de {time}', { time: timeS(s.ts) })}><time datetime={s.ts}>{timeS(s.ts)}</time><Icon name="play" size={10} /></button>
        {:else}
          <time class="ts" datetime={s.ts} title={t('{offset} depuis le début', { offset: offset(s.t0) })}>{timeS(s.ts)}</time>
        {/if}
        <span class="av">{#if !sameAsPrev}<span class="avatar" aria-hidden="true">{initial(speakerName(s.speaker, detail.speakers))}</span>{/if}</span>
        <div class="bc">
          {#if !sameAsPrev}<div class="who">{@render speakerTag(s.speaker, `seg-${s.id}`)}</div>{/if}
          <!-- A click on the sentence plays it when its audio is kept; the time button does the same from the keyboard. -->
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
          <p class="text" class:playable={canPlay(meetingId, s.t0, s.private, s.id)} lang={transcriptLang(m.project_id)} onclick={(e) => playSentence(e, s)}>
            {#if s.private}<span class="priv" title={t('Aparté : exclu du compte rendu')}><Icon name="lock" size={11} /> {t('Privé')}</span>{/if}
            {#if hasNoAudio(meetingId, s.id)}<span class="noaudio" title={t('Phrase reçue dans un fichier Sténo fusionné : elle n’a pas été enregistrée sur cet ordinateur.')}>{t('Pas d’audio pour ce passage')}</span>{/if}
            {s.text}
            {#if s.request_id}
              <button class="cmd" onclick={() => setQuery({ tab: 'requests', request: s.request_id })} title={t('Voir la demande')}>
                <Icon name="ask" size={11} /> {t('Demande')}
              </button>
            {/if}
          </p>
        </div>
        {#if selecting}
          {#if selectable(s)}
            <input
              type="checkbox"
              class="pick"
              data-pick
              checked={picked.includes(s.id)}
              onclick={(e) => { e.preventDefault(); togglePick(i, e.shiftKey); }}
              aria-label={t('Garder la phrase de {time} dans l’extrait', { time: timeS(s.ts) })}
            />
          {:else}
            <span class="nopick" title={t('Aparté : jamais dans un extrait')}><Icon name="lock" size={12} /></span>
          {/if}
        {:else}
          <button class="del" data-remove onclick={() => removeSegment(s.id, i)} title={t('Supprimer cette phrase (jamais dite)')} aria-label={t('Supprimer cette phrase')}><Icon name="trash" size={13} /></button>
        {/if}
      </li>
    {/each}
  </ol>

  {#if selecting}
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions (Escape leaves the selection from the bar too) -->
    <form class="pickbar row" role="group" aria-label={t('Nouvel extrait')} onkeydown={selectionKey} onsubmit={(e) => { e.preventDefault(); void saveExtract(); }}>
      <span class="small tnum" role="status">{tn(pickedCount, '{n} phrase choisie', '{n} phrases choisies')}</span>
      <input class="input grow" bind:value={extractTitle} maxlength={MAX_EXTRACT_TITLE} placeholder={t('Titre ou commentaire (facultatif)')} aria-label={t('Titre ou commentaire de l’extrait (facultatif)')} />
      <button type="button" class="btn sm" onclick={stopSelecting}>{t('Annuler')}</button>
      <button type="submit" class="btn sm primary" disabled={!pickedCount || saving}>{t('Enregistrer comme extrait')}</button>
    </form>
  {/if}

  {#if echoCount || (!showPrivate && loaded)}
    <p class="foot faint small"><Icon name="info" size={13} />
      {#if echoCount}{tn(echoCount, '{n} écho masqué (votre micro a capté le son de l’appel).', '{n} échos masqués (votre micro a capté le son de l’appel).')}{/if}
      {#if !showPrivate}{' '}{t('Les phrases privées sont masquées.')}{/if}
    </p>
  {/if}
</div>

<style>
  .wrap { padding: 0 32px 48px; max-width: 920px; }
  .toolbar {
    gap: 6px;
    padding: 14px 0 12px;
    margin-bottom: 6px;
    border-bottom: 1px solid var(--line);
    position: sticky;
    top: 0;
    background: var(--surface);
    z-index: 2;
  }
  .toolbar .label { margin-right: 6px; }
  .priv-toggle { gap: 8px; color: var(--text-2); }
  .sp {
    border: 0;
    background: transparent;
    color: color-mix(in srgb, var(--c) 80%, var(--text));
    font: inherit;
    font-weight: 600;
    font-size: var(--fs-meta);
    height: 24px;
    padding: 0 8px;
    border-radius: var(--r-pill);
    display: inline-flex;
    align-items: center;
    gap: 6px;
    max-width: 100%;
    white-space: nowrap;
    transition: background var(--t-fast) var(--ease);
  }
  .toolbar .sp { background: color-mix(in srgb, var(--c) 10%, transparent); padding-left: 3px; }
  .sp:hover { background: color-mix(in srgb, var(--c) 16%, transparent); }
  .who .sp { margin-left: -8px; height: 20px; }
  .avatar.mini { width: 18px; height: 18px; font-size: 9.5px; --c: inherit; }
  .orig { font-weight: 500; color: var(--text-2); font-size: var(--fs-micro); }
  .sp-input {
    height: 24px;
    width: 130px;
    padding: 0 8px;
    border: 1px solid var(--c);
    border-radius: 7px;
    font: inherit;
    font-size: var(--fs-meta);
    background: var(--surface);
    color: var(--text);
    outline: none;
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--c) 18%, transparent);
  }
  .segs { list-style: none; margin: 0; padding: 0; }
  .extracts-sec { margin: 6px 0 14px; display: flex; flex-direction: column; gap: 8px; }
  .pick { width: 16px; height: 16px; margin: 4px; cursor: pointer; accent-color: var(--accent); }
  .nopick { display: grid; place-items: center; width: 24px; height: 24px; color: var(--text-3); }
  .pickbar {
    position: sticky;
    bottom: 12px;
    gap: 8px;
    margin-top: 16px;
    padding: 10px 12px;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--surface);
    box-shadow: var(--shadow);
    z-index: 2;
  }
  .del { all: unset; display: grid; place-items: center; width: 24px; height: 24px; border-radius: 6px; color: var(--text-3); opacity: 0; cursor: pointer; transition: opacity var(--t-fast) var(--ease); }
  .seg:hover .del, .del:focus-visible { opacity: 1; }
  .del:hover { color: var(--err); background: var(--err-soft); }
  .seg { display: grid; grid-template-columns: 58px 32px 1fr 24px; column-gap: 10px; padding-top: 14px; align-items: start; }
  .seg.cont { padding-top: 0; }
  .ts { font-size: var(--fs-micro); color: var(--text-3); padding-top: 0; line-height: 24px; text-align: right; transition: opacity var(--t-fast) var(--ease); }
  .seg.cont .ts { opacity: 0; }
  .ts.play { all: unset; display: inline-flex; align-items: center; justify-content: flex-end; gap: 3px; font-size: var(--fs-micro); color: var(--accent-text); line-height: 24px; cursor: pointer; border-radius: 5px; }
  .ts.play:hover, .ts.play:focus-visible { background: var(--accent-soft); }
  .text.playable { cursor: pointer; }
  .noaudio { display: inline-flex; align-items: center; font-size: var(--fs-micro); color: var(--text-2); margin-right: 4px; padding: 0 6px; border-radius: var(--r-pill); background: var(--surface-2); }
  .text.playable:hover { background: var(--hover); border-radius: 6px; }
  .seg:hover .ts { opacity: 1; }
  .av { padding-top: 0; }
  .bc { min-width: 0; }
  .who { min-width: 0; line-height: 24px; display: flex; align-items: center; }
  .text { line-height: 1.55; font-size: var(--fs-body); padding: 1px 0; }
  .seg.private .text { color: var(--text-2); font-style: italic; }
  .seg.cmdseg .text { margin: 3px 0; padding: 6px 12px; border-radius: 0 9px 9px 0; background: var(--accent-soft); box-shadow: inset 2px 0 0 var(--accent); }
  /* The sentence opened from Search: highlighted for a moment, then while it keeps a visible focus. */
  .seg:focus { outline: none; }
  .seg .text { transition: background 600ms var(--ease), box-shadow 600ms var(--ease); }
  .seg.flash .text, .seg:focus-visible .text { border-radius: 6px; background: var(--accent-soft-2); box-shadow: 0 0 0 3px var(--accent-soft-2); }
  .priv { display: inline-flex; align-items: center; gap: 3px; font-style: normal; font-size: var(--fs-micro); color: var(--text-2); margin-right: 4px; padding: 0 6px; border-radius: var(--r-pill); background: var(--surface-2); }
  .cmd {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    margin-left: 8px;
    height: 20px;
    padding: 0 8px;
    border: 0;
    border-radius: var(--r-pill);
    background: var(--accent-soft-2);
    color: color-mix(in srgb, var(--accent-text) 80%, var(--text));
    font: inherit;
    font-size: var(--fs-micro);
    font-weight: 600;
    vertical-align: 1px;
    transition: background var(--t-fast) var(--ease);
  }
  .cmd:hover { background: var(--accent); color: var(--accent-ink); }
  .foot { margin-top: 24px; display: flex; align-items: center; gap: 6px; }
  .skel { padding: 24px 0 0 100px; }
</style>
