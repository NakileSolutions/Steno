<script lang="ts">
  import { onMount } from 'svelte';
  import { api, onEvent } from '../lib/api';
  import { router, navigate, setQuery, href } from '../lib/router.svelte';
  import type { MeetingAudio, MeetingDetail } from '../lib/types';
  import { duration, fullDate, longDate, time, MEETING_STATUS } from '../lib/format';
  import { confirmDialog, promptDialog, toast, toastError } from '../lib/ui.svelte';
  import { meetingCallChip } from '../lib/listening';
  import { prefs } from '../lib/prefs.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import ReportTab from './meeting/ReportTab.svelte';
  import TranscriptTab from './meeting/TranscriptTab.svelte';
  import RequestsTab from './meeting/RequestsTab.svelte';
  import NotesTab from './meeting/NotesTab.svelte';
  import PlannedPanel from './meeting/PlannedPanel.svelte';
  import MeetingAudioBar from '../lib/components/MeetingAudioBar.svelte';
  import { player } from '../lib/audioPlayer.svelte';
  import { i18n, t, tk, tn } from '../lib/i18n.svelte';
  import { loadProjects, pickable, projects } from '../lib/projects.svelte';
  import { capabilities } from '../lib/capabilities.svelte';
  import { clock, live } from '../lib/live.svelte';
  import { resumeStopped } from '../lib/stop.svelte';
  import { mergedMessage, stenoFiles } from '../lib/stenoFiles.svelte';

  let { id }: { id: string } = $props();

  let detail = $state<MeetingDetail | null>(null);
  let error = $state<string | null>(null);
  // Kept meeting audio (D-004): shared with the transcript and the summary, whose sentences play it.
  let audio = $state<MeetingAudio | null>(null);
  function setAudio(a: MeetingAudio | null) {
    audio = a;
    player.audio = a;
  }

  const TABS = [
    { id: 'report', label: tk('Compte rendu') },
    { id: 'transcript', label: tk('Transcription') },
    { id: 'requests', label: tk('Demandes') },
    { id: 'notes', label: tk('Notes') },
  ] as const;
  const tab = $derived(TABS.some((x) => x.id === router.route.query.tab) ? router.route.query.tab : 'report');

  // Calendar series of the recurring event the meeting comes from, if any.
  let series = $state<{ id: string; title: string; projectId: number | null } | null>(null);
  // Until when the core lets this meeting be resumed.
  let resumableUntil = $state<string | null>(null);
  const resumable = $derived(!!resumableUntil && Date.parse(resumableUntil) > clock.now && !live.s.meeting);
  let resuming = $state(false);
  async function resume() {
    resuming = true;
    try {
      await resumeStopped(id);
    } catch (e) {
      toastError(e);
      void load();
    } finally {
      resuming = false;
    }
  }
  // Reloads can overlap (`steno://meetings` fires for any meeting): only the latest one is applied.
  let seq = 0;
  async function load() {
    const mine = ++seq;
    try {
      const d = await api.getMeeting(id);
      if (mine !== seq) return;
      detail = d;
      error = null;
      const a = await api.getMeetingAudio(id).catch(() => null);
      if (mine !== seq) return;
      setAudio(a);
      const c = await api.getMeetingContext(id).catch(() => null);
      if (mine !== seq) return;
      resumableUntil = c?.resumable_until ?? null;
      series = c?.series ? { id: c.series, title: c.series_title ?? '', projectId: c.series_project_id ?? null } : null;
    } catch (e) {
      if (mine !== seq) return;
      // A failed background reload keeps the meeting the user is reading; only the first load
      // replaces the page with the error.
      if (detail?.meeting.id === id) toastError(e);
      else error = e instanceof Error ? e.message : String(e);
    }
  }

  onMount(() => {
    load();
    const uns = [
      onEvent('steno://report', (p) => p.meeting_id === id && load()),
      onEvent('steno://meetings', () => load()),
      onEvent('steno://request', (r) => {
        if (!detail || r.meeting_id !== id) return;
        const i = detail.requests.findIndex((x) => x.id === r.id);
        if (i >= 0) detail.requests[i] = r;
        else detail.requests.push(r);
      }),
    ];
    return () => {
      uns.forEach((u) => u());
      player.audio = null;
      player.ask = null;
    };
  });

  const m = $derived(detail?.meeting);
  const callApp = $derived(meetingCallChip(m?.call_app, prefs.callApps));

  // Changement d'onglet : on repart du haut (sauf pour une demande ciblée, qui se place seule).
  // A sentence opened from Search (`?segment=<id>`) places itself too.
  let panel: HTMLElement | undefined = $state();
  $effect(() => {
    void tab;
    if (panel && !router.route.query.request && !router.route.query.segment) panel.scrollTop = 0;
  });

  async function rename() {
    if (!m) return;
    const title = await promptDialog({ title: t('Renommer la réunion'), value: m.title ?? '', placeholder: t('Titre de la réunion') });
    if (title === null || !title.trim()) return;
    try {
      await api.renameMeeting(id, title.trim());
      await load();
    } catch (e) {
      toastError(e);
    }
  }

  async function toggleConfidential() {
    if (!m) return;
    const on = !m.confidential;
    if (on && !(await confirmDialog({
      title: t('Marquer comme confidentielle ?'),
      message: !capabilities.confidential_summary
        ? t('Plus aucun appel à une IA qui quitte l’ordinateur pour cette réunion : ni compte rendu, ni corrélation, ni demande.')
        : detail?.report
          ? t('Plus aucun appel à une IA qui quitte l’ordinateur pour cette réunion : ni corrélation, ni demande. Le compte rendu existant, déjà rédigé par votre agent IA, reste consultable ; une nouvelle version ne pourra l’être que par l’IA locale.')
          : t('Plus aucun appel à une IA qui quitte l’ordinateur pour cette réunion : ni corrélation, ni demande ; son compte rendu ne sera rédigé que par l’IA locale.'),
      confirm: t('Marquer confidentielle'),
    }))) return;
    try {
      await api.setConfidential(id, on);
      await load();
      toast(on ? t('Réunion marquée confidentielle.') : t('La réunion n’est plus confidentielle.'));
    } catch (e) {
      toastError(e);
    }
  }

  async function changeProject(v: string) {
    if (!m) return;
    try {
      await api.setMeetingProject(id, v ? Number(v) : null);
      await load();
      await loadProjects();
      if (v && detail?.report && m.status !== 'live') toast(t('Projet changé. Régénérez le compte rendu pour utiliser son contexte et son format.'));
    } catch (e) {
      toastError(e);
    }
  }

  async function linkSeries(link: boolean) {
    try {
      const n = await api.linkCalendarSeries(id, link);
      await load();
      if (link) toast(n ? tn(n, 'Série rattachée : une autre réunion a rejoint le projet.', 'Série rattachée : {n} autres réunions ont rejoint le projet.') : t('Série rattachée : les prochaines réunions rejoindront le projet.'));
    } catch (e) {
      toastError(e);
    }
  }

  // A newer export of this imported meeting (or of a file merged into it), received from a `.steno`
  // file: offered, never applied by itself. For a merged file, only its new content is merged.
  const update = $derived(stenoFiles.update?.meetingId === id ? stenoFiles.update : null);
  const remerge = $derived(!!update?.preview.existing?.merged);
  let updating = $state(false);
  async function applyUpdate() {
    if (!update) return;
    updating = true;
    try {
      if (remerge) {
        const out = update.password ? await api.mergeMeetingFile(update.data, id, update.password) : await api.mergeMeetingFile(update.data, id);
        stenoFiles.update = null;
        toast(mergedMessage(out));
      } else {
        const out = await api.importMeetingFile(update.data, { update: true, ...(update.password ? { password: update.password } : {}) });
        stenoFiles.update = null;
        toast(out.status === 'updated' ? t('Réunion mise à jour.') : t('Cette réunion est déjà à jour.'));
      }
      await load();
    } catch (e) {
      toastError(e);
    } finally {
      updating = false;
    }
  }

  async function remove() {
    if (!m) return;
    if (!(await confirmDialog({
      title: t('Supprimer cette réunion ?'),
      message: t('« {title} » : transcription, compte rendu, demandes et notes seront supprimés définitivement.', { title: m.title ?? t('Sans titre') }),
      confirm: t('Supprimer'),
      danger: true,
    }))) return;
    try {
      await api.deleteMeeting(id);
      toast(t('Réunion supprimée.'));
      navigate('/meetings');
    } catch (e) {
      toastError(e);
    }
  }

  function tabKey(e: KeyboardEvent) {
    const i = TABS.findIndex((x) => x.id === tab);
    let j = -1;
    if (e.key === 'ArrowRight') j = (i + 1) % TABS.length;
    else if (e.key === 'ArrowLeft') j = (i - 1 + TABS.length) % TABS.length;
    if (j < 0) return;
    e.preventDefault();
    setQuery({ tab: TABS[j].id, request: null, segment: null });
    document.getElementById(`tab-${TABS[j].id}`)?.focus();
  }

  // Indicateur d'onglet glissant.
  let tabEls = $state<Record<string, HTMLButtonElement>>({});
  let ind = $state({ left: 0, width: 0, ready: false });
  $effect(() => {
    void counts[tab];
    void i18n.lang;
    const el = tabEls[tab];
    if (el) ind = { left: el.offsetLeft, width: el.offsetWidth, ready: true };
  });

  const counts = $derived({
    report: detail?.report_versions.length ? `v${detail.report?.version}` : '',
    transcript: '',
    requests: detail?.requests.length ? String(detail.requests.length) : '',
    notes: detail?.notes.length ? String(detail.notes.length) : '',
  } as Record<string, string>);
</script>

{#if error}
  <div class="empty full">
    <Icon name="warn" size={28} />
    <h2>{error}</h2>
    <a class="btn" href={href('/meetings')}>{t('Retour à la liste')}</a>
  </div>
{:else if detail && m}
  <div class="detail">
    <header class="dhead">
      <div class="row titlerow">
        <h1 class="grow">{m.title ?? t('Réunion sans titre')}</h1>
        <div class="row tools">
          {#if resumable}
            <button class="btn sm" onclick={resume} disabled={resuming} title={t('La même réunion continue : possible pendant 15 minutes après l’arrêt, tant qu’aucune autre n’a commencé.')}><Icon name="mic" size={14} />{t('Reprendre l’écoute')}</button>
          {/if}
          <button class="btn ghost icon" onclick={rename} title={t('Renommer')} aria-label={t('Renommer la réunion')}><Icon name="pencil" /></button>
          <button class="btn ghost icon" class:on={m.confidential} onclick={toggleConfidential} title={m.confidential ? t('Confidentielle (cliquer pour lever)') : t('Marquer confidentielle')} aria-label={t('Réunion confidentielle')} aria-pressed={m.confidential}><Icon name="lock" /></button>
          <!-- The meeting being listened to cannot be deleted: listening never stops on its own. -->
          <button class="btn ghost icon" onclick={remove} disabled={m.status === 'live'} title={m.status === 'live' ? t('Arrêtez l’écoute pour supprimer cette réunion') : t('Supprimer')} aria-label={t('Supprimer la réunion')}><Icon name="trash" /></button>
        </div>
      </div>
      {#if detail.import}
        <!-- The sender's name is what they typed: plain text, never trusted. -->
        <p class="imported small muted">
          <Icon name="file" size={13} />
          {#if detail.import.from}
            {t('Importée de {sender} le {date} (exportée le {exported})', { sender: detail.import.from, date: longDate(detail.import.imported_at), exported: longDate(detail.import.exported_at) })}
          {:else}
            {t('Importée le {date} (exportée le {exported})', { date: longDate(detail.import.imported_at), exported: longDate(detail.import.exported_at) })}
          {/if}
        </p>
      {/if}
      <div class="row meta wrap">
        <span class="mi"><Icon name="calendar" size={13} />{fullDate(m.started_at)}</span>
        <span class="mi tnum"><Icon name="clock" size={13} />{time(m.started_at)}{#if m.ended_at}{' – '}{time(m.ended_at)}{/if}{#if m.status !== 'planned'}<span class="sep">·</span>{duration(m.started_at, m.ended_at)}{/if}</span>
        {#if callApp}<span class="mi app" title={t('Appel {app}', { app: callApp })}><Icon name="phone" size={13} />{callApp}</span>{/if}
        <span class="mi proj">
          <Icon name="project" size={13} />
          <select class="projsel" value={m.project_id ? String(m.project_id) : ''} onchange={(e) => changeProject(e.currentTarget.value)} aria-label={t('Projet de la réunion')}>
            <option value="">{t('Sans projet')}</option>
            {#each pickable(projects.list, m.project_id) as p (p.id)}<option value={String(p.id)}>{p.name}</option>{/each}
          </select>
          {#if m.project_id}<a class="projlink" href={href(`/projects/${m.project_id}`)} title={t('Ouvrir le projet')} aria-label={t('Ouvrir le projet')}><Icon name="arrowright" size={12} /></a>{/if}
        </span>
        {#if series && m.project_id}
          {#if series.projectId === m.project_id}
            <span class="mi series" title={t('Toutes les réunions « {title} » du calendrier rejoignent ce projet.', { title: series.title })}>
              <Icon name="refresh" size={13} />{t('Série rattachée')}
              <button class="btn ghost sm icon" onclick={() => linkSeries(false)} aria-label={t('Détacher la série « {title} » du projet', { title: series.title })}><Icon name="x" size={11} /></button>
            </span>
          {:else}
            <button class="btn ghost sm" onclick={() => linkSeries(true)} title={t('Toutes les réunions « {title} » du calendrier rejoindront ce projet.', { title: series.title })}><Icon name="refresh" size={12} />{t('Rattacher toute la série')}</button>
          {/if}
        {/if}
        {#if detail.speakers.length}
          <span class="mi"><Icon name="users" size={13} />{tn(detail.speakers.length, '{n} intervenant', '{n} intervenants')}</span>
        {/if}
        {#if m.status === 'live'}<span class="badge live"><span class="dot live" style="width:6px;height:6px"></span>{t('En direct')}</span>
        {:else if m.status !== 'done'}<span class="badge">{t(MEETING_STATUS[m.status])}</span>{/if}
        {#if m.confidential}<span class="badge warn"><Icon name="lock" size={11} /> {t('Confidentielle')}</span>{/if}
        {#if detail.report?.correlated}<span class="badge accent"><Icon name="link2" size={11} /> {t('Corrélée')}</span>{/if}
      </div>
      {#if audio}<MeetingAudioBar meeting={m} {audio} changed={setAudio} />{/if}
      {#if update}
        <div class="update row" role="status">
          <Icon name="refresh" size={15} />
          <div class="grow">
            {#if remerge}
              <p class="small">
                {#if update.preview.sender}{t('Une version plus récente du fichier fusionné dans cette réunion a été reçue de {sender}.', { sender: update.preview.sender })}
                {:else}{t('Une version plus récente du fichier fusionné dans cette réunion a été reçue (expéditeur non indiqué).')}{/if}
              </p>
              <p class="faint small">
                {#if update.preview.existing?.from}{t('Fusion précédente : {sender}.', { sender: update.preview.existing.from })}
                {:else}{t('Fusion précédente : expéditeur non indiqué.')}{/if}
                {t('Noms saisis par les expéditeurs, non vérifiés. Seul son nouveau contenu est ajouté : rien de la réunion n’est retiré.')}
              </p>
            {:else}
              <p class="small">
                {#if update.preview.sender}{t('Une version plus récente de cette réunion a été reçue de {sender}.', { sender: update.preview.sender })}
                {:else}{t('Une version plus récente de cette réunion a été reçue (expéditeur non indiqué).')}{/if}
              </p>
              <p class="faint small">
                {#if update.preview.existing?.from}{t('Import précédent : {sender}.', { sender: update.preview.existing.from })}
                {:else}{t('Import précédent : expéditeur non indiqué.')}{/if}
                {t('Noms saisis par les expéditeurs, non vérifiés. Le titre, le projet et la confidentialité restent les vôtres.')}
              </p>
            {/if}
          </div>
          <button class="btn sm primary" onclick={applyUpdate} disabled={updating}>{t('Mettre à jour')}</button>
          <button class="btn sm" onclick={() => (stenoFiles.update = null)}>{t('Ignorer')}</button>
        </div>
      {/if}
      {#if m.status !== 'planned'}
      <div class="tabs" role="tablist" aria-label={t('Sections de la réunion')} tabindex="-1" onkeydown={tabKey}>
        {#each TABS as tb (tb.id)}
          <button
            id="tab-{tb.id}"
            role="tab"
            aria-selected={tab === tb.id}
            aria-controls="panel"
            tabindex={tab === tb.id ? 0 : -1}
            bind:this={tabEls[tb.id]}
            onclick={() => setQuery({ tab: tb.id, request: null, segment: null })}
          >
            {t(tb.label)}{#if counts[tb.id]}<span class="cnt">{counts[tb.id]}</span>{/if}
          </button>
        {/each}
        <span class="ind" class:ready={ind.ready} style="transform: translateX({ind.left}px); width: {ind.width}px" aria-hidden="true"></span>
      </div>
      {/if}
    </header>

    {#if m.status === 'planned'}
      <div class="panel scroll"><PlannedPanel {detail} /></div>
    {:else}
    {#key tab}<div class="panel scroll" id="panel" role="tabpanel" aria-labelledby="tab-{tab}" bind:this={panel}>
      {#if tab === 'report'}
        <ReportTab {detail} reload={load} />
      {:else if tab === 'transcript'}
        <TranscriptTab {detail} focusId={router.route.query.segment} />
      {:else if tab === 'requests'}
        <RequestsTab {detail} focusId={router.route.query.request} />
      {:else}
        <NotesTab {detail} />
      {/if}
    </div>{/key}
    {/if}
  </div>
{/if}

<style>
  .detail { display: flex; flex-direction: column; height: 100%; min-height: 0; }
  .dhead { padding: 24px 32px 0; border-bottom: 1px solid var(--line); flex: none; }
  .titlerow { align-items: flex-start; }
  .titlerow h1 { padding-top: 1px; }
  .tools { gap: 2px; color: var(--text-2); }
  .btn.on { color: var(--warn); background: var(--warn-soft); }
  .meta { gap: 6px 14px; margin-top: 8px; color: var(--text-2); font-size: 12.5px; }
  .imported { display: flex; align-items: center; gap: 6px; margin-top: 4px; overflow-wrap: anywhere; }
  .imported :global(.icon) { color: var(--text-3); flex: none; }
  .update { gap: 10px; align-items: center; flex-wrap: wrap; margin-top: 12px; padding: 10px 12px; border-radius: var(--radius); background: var(--accent-soft); }
  .update p { margin: 0; overflow-wrap: anywhere; }
  .update > :global(.icon) { color: var(--accent-text); flex: none; }
  .mi { display: inline-flex; align-items: center; gap: 6px; }
  .mi :global(.icon) { color: var(--text-3); }
  .projsel { border: 0; background: transparent; color: inherit; font: inherit; padding: 0 2px; margin: 0 -2px; border-radius: 5px; cursor: pointer; max-width: 220px; }
  .projsel:hover { background: var(--hover); }
  .projlink { display: inline-flex; color: var(--text-3); }
  .projlink:hover { color: var(--accent-text); }
  .sep { color: var(--text-3); margin: 0 6px; }
  .tabs { position: relative; display: flex; gap: 4px; margin-top: 18px; margin-left: -10px; }
  .tabs button {
    position: relative;
    border: 0;
    background: none;
    height: 36px;
    padding: 0 10px 2px;
    font: inherit;
    font-weight: 500;
    color: var(--text-2);
    display: inline-flex;
    align-items: center;
    gap: 6px;
    border-radius: 7px 7px 0 0;
    transition: color var(--t-fast) var(--ease);
  }
  .tabs button:hover { color: var(--text); }
  .tabs button:focus-visible { outline-offset: -2px; border-radius: 7px; }
  .tabs button[aria-selected='true'] { color: var(--text); }
  .ind {
    position: absolute;
    left: 0;
    bottom: -1px;
    height: 2px;
    border-radius: 2px;
    background: var(--accent);
    opacity: 0;
    pointer-events: none;
  }
  .ind.ready { opacity: 1; transition: transform 180ms var(--ease), width 180ms var(--ease); }
  .cnt {
    min-width: 18px;
    height: 17px;
    padding: 0 5px;
    border-radius: var(--r-pill);
    background: var(--surface-2);
    font-size: var(--fs-micro);
    color: var(--text-2);
    font-weight: 600;
    display: inline-grid;
    place-items: center;
    font-variant-numeric: tabular-nums;
  }
  .tabs button[aria-selected='true'] .cnt { background: var(--accent-soft); color: var(--accent-text); }
  .panel { flex: 1; min-height: 0; animation: appear var(--t) var(--ease); }
  .empty.full { height: 100%; }

  /* Narrow window (text zoomed in): the tabs go on two lines instead of out of the window, each
     underlining itself (the sliding indicator only moves sideways). */
  @media (max-width: 680px) {
    .tabs { flex-wrap: wrap; }
    .ind { display: none; }
    .tabs button[aria-selected='true'] { box-shadow: inset 0 -2px 0 var(--accent); }
  }
</style>
