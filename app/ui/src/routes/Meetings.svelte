<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { api, onEvent } from '../lib/api';
  import { router, href } from '../lib/router.svelte';
  import type { MeetingFilter, MeetingSummary, Upcoming } from '../lib/types';
  import { navigate } from '../lib/router.svelte';
  import PlanDialog from '../lib/components/PlanDialog.svelte';
  import { cleanSnippet, debounce, duration, highlight, isoDate, time, upcomingDay } from '../lib/format';
  import { groupByDay } from '../lib/group';
  import { meetingCallChip } from '../lib/listening';
  import { prefs } from '../lib/prefs.svelte';
  import { toastError } from '../lib/ui.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import Translated from '../lib/components/Translated.svelte';
  import MeetingDetail from './MeetingDetail.svelte';
  import { i18n, t, tn } from '../lib/i18n.svelte';
  import { isLinux, isWindows } from '../lib/platform';
  import { pickable, projectName, projects } from '../lib/projects.svelte';
  import { askShareSelection, pickStenoFile } from '../lib/stenoFiles.svelte';
  import { pickRecording } from '../lib/recordingImport.svelte';
  import { createSelection, escapeClears } from '../lib/selection.svelte';
  import SelectionBar from '../lib/components/SelectionBar.svelte';
  import BulkDeleteDialog, { type BulkDeleteRequest } from '../lib/components/BulkDeleteDialog.svelte';

  let query = $state('');
  let period = $state<'all' | '7' | '30' | 'custom'>('all');
  let from = $state('');
  let to = $state('');
  let correlated = $state<'all' | 'yes' | 'no'>('all');
  let openActions = $state(false);
  /** `all`, `none` (sans projet) ou l'identifiant d'un projet. */
  let project = $state('all');
  let list = $state<MeetingSummary[]>([]);
  let loading = $state(true);
  /** The last page asked for was full: older meetings may follow. */
  let more = $state(false);
  let loadingMore = $state(false);
  let showFilters = $state(false);

  const selected = $derived(router.route.parts[1]);
  const activeFilters = $derived((period !== 'all' ? 1 : 0) + (correlated !== 'all' ? 1 : 0) + (openActions ? 1 : 0) + (project !== 'all' ? 1 : 0));

  /** Meetings asked for at a time; "Show older meetings" asks for the next page. */
  const PAGE = 100;

  function filter(): MeetingFilter {
    const f: MeetingFilter = {};
    if (query.trim()) f.query = query.trim();
    if (period === '7' || period === '30') {
      const d = new Date();
      d.setDate(d.getDate() - Number(period));
      f.from = isoDate(d);
    } else if (period === 'custom') {
      if (from) f.from = from;
      if (to) f.to = to;
    }
    if (correlated !== 'all') f.correlated = correlated === 'yes';
    if (openActions) f.openActions = true;
    if (project === 'none') f.noProject = true;
    else if (project !== 'all') f.projectId = Number(project);
    return f;
  }

  // Said by screen readers after a search or a filter change, not after a reload caused by an
  // event (a meeting updated while the list is filtered), so it is spoken once per search.
  let resultsStatus = $state('');
  let announce = false;

  // Every request (first page, reload, older page) takes a number: only the latest one's answer
  // is shown, so an older page that answers after the filters changed is dropped.
  let seq = 0;
  /** Loads the first `rows` meetings of the current filters, replacing the list. */
  async function load(rows = PAGE, announceResults = false) {
    const my = ++seq;
    if (announceResults) announce = true;
    try {
      const l = await api.listMeetings({ ...filter(), limit: rows });
      if (my === seq) {
        list = l;
        more = l.length === rows;
        if (announce) {
          announce = false;
          // Announced only with a query or a filter: « À venir » is hidden then, so every meeting
          // answered (planned ones included) is listed in its day.
          const n = l.length;
          resultsStatus = !query.trim() && !activeFilters ? '' : n ? tn(n, '{n} réunion trouvée', '{n} réunions trouvées') : t('Aucune réunion ne correspond.');
        }
      }
    } catch (e) {
      toastError(e);
    } finally {
      loading = false;
      if (my === seq) loadingMore = false;
    }
  }
  /** Reloads as many meetings as are shown (whole pages), so the list does not shrink under the user. */
  function reload() {
    return load(Math.max(PAGE, Math.ceil(list.length / PAGE) * PAGE));
  }
  /** Appends the next page of older meetings. */
  async function loadMore() {
    const my = ++seq;
    loadingMore = true;
    try {
      const l = await api.listMeetings({ ...filter(), limit: PAGE, offset: list.length });
      if (my === seq) {
        // A meeting added meanwhile shifts the pages: never show one twice.
        const ids = new Set(list.map((m) => m.id));
        list = [...list, ...l.filter((m) => !ids.has(m.id))];
        more = l.length === PAGE;
      }
    } catch (e) {
      toastError(e);
    } finally {
      if (my === seq) loadingMore = false;
    }
  }
  const loadSoon = debounce(() => load(PAGE, true), 180);

  $effect(() => {
    // Reload on every filter change. The text query is not part of it: it goes through the
    // debounce (`loadSoon`), otherwise every keystroke would run one more search.
    void [period, from, to, correlated, openActions, project];
    untrack(() => load(PAGE, true));
  });

  // ---- À venir : réunions prévues et calendrier ----
  let upcoming = $state<Upcoming | null>(null);
  let planOpen = $state(false);
  async function loadUpcoming() {
    try {
      upcoming = await api.upcoming(7);
    } catch {
      upcoming = null;
    }
  }
  onMount(() => {
    loadUpcoming();
    // Back from System Settings (or from the macOS prompt): calendar access may have changed.
    window.addEventListener('focus', loadUpcoming);
    const off = onEvent('steno://meetings', () => {
      reload();
      loadUpcoming();
    });
    return () => {
      off();
      window.removeEventListener('focus', loadUpcoming);
      stopCalendarWatch();
    };
  });
  const showUpcoming = $derived(!query.trim() && activeFilters === 0);
  const freeEvents = $derived((upcoming?.events ?? []).filter((e) => !e.meeting_id).slice(0, 8));
  async function prepareEvent(e: { id: string; title: string; start: string }) {
    try {
      const m = await api.planMeeting(e.title, e.start, e.id);
      navigate(`/meetings/${m.id}`);
    } catch (err) {
      toastError(err);
    }
  }
  // `requestPermission` only forwards the request to the audio sidecar: macOS shows its prompt
  // afterwards and the user may take a while to answer it. Check again every second, for up to a
  // minute, until the calendar state changes.
  let calendarWatch = 0;
  let calendarTimer: ReturnType<typeof setTimeout> | undefined;
  function stopCalendarWatch() {
    calendarWatch++;
    clearTimeout(calendarTimer);
  }
  function watchCalendar() {
    stopCalendarWatch();
    const my = calendarWatch;
    const before = upcoming?.calendar;
    let left = 60;
    const next = () => {
      calendarTimer = setTimeout(async () => {
        await loadUpcoming();
        if (my !== calendarWatch) return;
        if ((!upcoming || upcoming.calendar === before) && --left > 0) next();
      }, 1000);
    };
    next();
  }
  async function connectCalendar() {
    try {
      // Once denied, macOS never asks again: only System Settings can turn access back on.
      if (calendarDenied) await api.openPermissionSettings('calendar');
      else await api.requestPermission('calendar');
      watchCalendar();
    } catch (e) {
      toastError(e);
    }
  }
  const calendarDenied = $derived(!isLinux && !isWindows && upcoming?.calendar === 'denied');

  // A planned meeting shown under « À venir » is not repeated in its day. The others stay in
  // their day: those that match a filter (« À venir » is hidden then), and those planned more
  // than a day ago that never started, which « À venir » leaves out.
  const inUpcoming = $derived(new Set(showUpcoming ? (upcoming?.planned ?? []).map((p) => p.id) : []));
  const groups = $derived.by(() => {
    void i18n.lang;
    return groupByDay(list.filter((m) => !inUpcoming.has(m.id)));
  });
  /** A planned meeting whose time has passed: it was never started. */
  const missed = (m: MeetingSummary) => m.status === 'planned' && Date.parse(m.started_at) < Date.now();

  // ---- Selection of several meetings (rows shown only), then an action on all of them ----
  // Planned meetings cannot be selected: the bulk deletion leaves them out.
  const selection = createSelection<string>();
  const shown = $derived(groups.flatMap((g) => g.items.filter((m) => m.status !== 'planned').map((m) => m.id)));
  $effect(() => {
    const rows = shown;
    untrack(() => selection.keep(rows));
  });
  let bulk = $state<BulkDeleteRequest | null>(null);
  const selectedNames = () => Object.fromEntries(list.filter((m) => selection.has(m.id)).map((m) => [m.id, m.title ?? t('Réunion sans titre')]));
  function askDelete() {
    bulk = { kind: 'meetings', ids: [...selection.ids], names: selectedNames() };
  }
  function askShare() {
    askShareSelection({ meetingIds: [...selection.ids] }, selectedNames());
  }
  function deleted(ids: (string | number)[]) {
    selection.clear();
    if (selected && ids.includes(selected)) navigate('/meetings');
    reload();
  }

  function listKeydown(e: KeyboardEvent) {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    const links = [...document.querySelectorAll<HTMLAnchorElement>('.mlist a.mitem')];
    const i = links.indexOf(document.activeElement as HTMLAnchorElement);
    const next = links[e.key === 'ArrowDown' ? Math.min(links.length - 1, i + 1) : Math.max(0, i - 1)];
    if (next) {
      e.preventDefault();
      next.focus();
      next.click();
    }
  }
</script>

<svelte:window onkeydown={(e) => escapeClears(e, selection)} />

<div class="split">
  <section class="listpane" aria-label={t('Liste des réunions')}>
    <header class="lhead">
      <div class="row">
        <h1 class="grow">{t('Réunions')}</h1>
        <button class="btn ghost sm icon" onclick={pickRecording} title={t('Importer un enregistrement audio ou vidéo comme réunion (ou déposez le fichier sur la fenêtre)')} aria-label={t('Importer un enregistrement…')}><Icon name="mic" size={14} /></button>
        <button class="btn ghost sm icon" onclick={pickStenoFile} title={t('Ouvrir une réunion, un projet ou une archive reçus en fichiers Sténo (.steno, .zip)')} aria-label={t('Ouvrir un fichier Sténo…')}><Icon name="file" size={14} /></button>
        <button class="btn ghost sm" class:on={showFilters || activeFilters > 0} onclick={() => (showFilters = !showFilters)} aria-expanded={showFilters} aria-controls="mfilters">
          {t('Filtres')}{#if activeFilters}{' · '}{activeFilters}{/if}
        </button>
      </div>
      <label class="searchbox">
        <Icon name="search" size={14} />
        <input
          data-search
          type="search"
          placeholder={t('Rechercher dans les réunions')}
          title={t('Plein texte : transcriptions et comptes rendus')}
          aria-label={t('Rechercher dans les réunions')}
          bind:value={query}
          oninput={loadSoon}
        />
        {#if prefs.slashSearch}<kbd>/</kbd>{/if}
      </label>
      {#if showFilters}
        <div class="filters" id="mfilters">
          <div class="frow">
            <span class="faint small">{t('Période')}</span>
            <select class="input" bind:value={period} aria-label={t('Période')}>
              <option value="all">{t('Tout')}</option>
              <option value="7">{t('7 derniers jours')}</option>
              <option value="30">{t('30 derniers jours')}</option>
              <option value="custom">{t('Dates…')}</option>
            </select>
          </div>
          {#if period === 'custom'}
            <div class="frow">
              <input class="input" type="date" bind:value={from} aria-label={t('Du')} />
              <span class="faint">→</span>
              <input class="input" type="date" bind:value={to} aria-label={t('Au')} />
            </div>
          {/if}
          <div class="frow">
            <span class="faint small">{t('Corrélation')}</span>
            <select class="input" bind:value={correlated} aria-label={t('Corrélation')}>
              <option value="all">{t('Toutes')}</option>
              <option value="yes">{t('Corrélées')}</option>
              <option value="no">{t('Non corrélées')}</option>
            </select>
          </div>
          {#if projects.list.length}
            <div class="frow">
              <span class="faint small">{t('Projet')}</span>
              <select class="input" bind:value={project} aria-label={t('Projet')}>
                <option value="all">{t('Tous')}</option>
                <option value="none">{t('Sans projet')}</option>
                {#each pickable(projects.list, project === 'all' || project === 'none' ? null : Number(project)) as p (p.id)}<option value={String(p.id)}>{p.name}</option>{/each}
              </select>
            </div>
          {/if}
          <label class="check small"><input type="checkbox" bind:checked={openActions} /> {t('Avec des actions ouvertes')}</label>
        </div>
      {/if}
    </header>

    {#if selection.size}
      <SelectionBar
        count={selection.size}
        total={shown.length}
        label={tn(selection.size, '{n} réunion sélectionnée', '{n} réunions sélectionnées')}
        onall={(on) => selection.all(shown, on)}
        onclear={selection.clear}
        onshare={askShare}
        ondelete={askDelete}
      />
    {/if}

    <p class="sr-only" role="status">{resultsStatus}</p>
    <!-- svelte-ignore a11y_no_static_element_interactions (delegated arrow keys of the focused links inside the list) -->
    <div class="mlist scroll" class:selecting={selection.size > 0} onkeydown={listKeydown}>
      {#if loading && !list.length}
        <div class="skel" aria-hidden="true">
          {#each [0, 1, 2, 3] as k (k)}
            <div class="skel-item"><span class="skeleton" style="width: {68 - k * 9}%"></span><span class="skeleton short"></span></div>
          {/each}
        </div>
      {:else if !list.length}
        <div class="empty">
          <Icon name="meetings" size={24} stroke={1.5} />
          <p>{query || activeFilters ? t('Aucune réunion ne correspond.') : t('Aucune réunion pour l’instant.')}</p>
        </div>
      {/if}
      {#if showUpcoming}
        <div class="upcoming" aria-label={t('À venir')}>
          <div class="row uphead">
            <h2 class="label day grow">{t('À venir')}</h2>
            <button class="btn ghost sm" onclick={() => (planOpen = true)}><Icon name="plus" size={13} />{t('Prévoir')}</button>
          </div>
          {#each upcoming?.planned ?? [] as p (p.id)}
            <a class="mitem planned" class:sel={selected === p.id} href={href(`/meetings/${p.id}`)}>
              <div class="row top">
                <span class="title grow ellipsis">{p.title ?? t('Réunion sans titre')}</span>
                <span class="when">{upcomingDay(p.started_at)} · {time(p.started_at)}</span>
              </div>
              <div class="row meta"><span class="pill acc"><Icon name="calendar" size={11} /> {t('Prévue')}</span></div>
            </a>
          {/each}
          {#each freeEvents as e (e.id)}
            <div class="mitem event">
              <div class="row top">
                <span class="title grow ellipsis">{e.title || t('Sans titre')}</span>
                <span class="when">{upcomingDay(e.start)} · {time(e.start)}</span>
              </div>
              <div class="row meta">
                <span class="pill"><Icon name="calendar" size={11} /> {e.calendar ?? t('Calendrier')}</span>
                {#if e.attendees.some((x) => !x.me)}<span class="pill"><Icon name="users" size={11} /> {tn(e.attendees.filter((x) => !x.me).length, '{n} invité', '{n} invités')}</span>{/if}
                <span class="grow"></span>
                <button class="btn sm" onclick={() => prepareEvent(e)}>{t('Préparer')}</button>
              </div>
            </div>
          {/each}
          {#if upcoming && !upcoming.planned.length && !freeEvents.length}
            <p class="faint small upempty">{t('Aucune réunion à venir.')}</p>
          {/if}
          <!-- Windows has no calendar source yet: nothing to connect. -->
          {#if upcoming && !isWindows && upcoming.calendar !== 'granted' && !(isLinux && upcoming.calendar === 'unavailable')}
            <button class="btn ghost sm cal" onclick={connectCalendar}><Icon name="calendar" size={13} />{calendarDenied ? t('Autoriser l’accès au calendrier dans les Réglages Système') : t('Afficher les réunions de mon calendrier')}</button>
          {/if}
        </div>
      {/if}
      {#each groups as g (g.day)}
        <h2 class="label day">{g.day}</h2>
        {#each g.items as m (m.id)}
          <div class="mrow">
            {#if m.status !== 'planned'}
              <input
                type="checkbox"
                class="pick"
                checked={selection.has(m.id)}
                onchange={(e) => selection.toggle(m.id, e.currentTarget.checked)}
                aria-label={t('Sélectionner « {title} »', { title: m.title ?? t('Réunion sans titre') })}
              />
            {/if}
            <a class="mitem" class:sel={selected === m.id} href={href(`/meetings/${m.id}`)} aria-current={selected === m.id ? 'true' : undefined}>
              <div class="row top">
                <span class="title grow ellipsis">{m.title ?? t('Réunion sans titre')}</span>
                {#if m.status === 'live'}<span class="badge live"><span class="dot live" style="width:6px;height:6px"></span>{t('Direct')}</span>
                {:else}<span class="when">{time(m.started_at)}</span>{/if}
              </div>
              <div class="row meta">
                {#if m.status === 'planned'}<span class="pill acc"><Icon name="calendar" size={11} /> {missed(m) ? t('Prévue, non démarrée') : t('Prévue')}</span>
                {:else}<span class="tnum">{duration(m.started_at, m.ended_at)}</span>{/if}
                {#if projectName(projects.list, m.project_id)}<span class="pill proj" title={t('Projet')}><Icon name="project" size={11} /> {projectName(projects.list, m.project_id)}</span>{/if}
                {#if m.call_app}{@const app = meetingCallChip(m.call_app, prefs.callApps)}<span class="pill app" title={t('Appel {app}', { app: app ?? '' })}><Icon name="phone" size={11} /> {app}</span>{/if}
                {#if m.confidential}<span class="pill" title={t('Confidentielle')}><Icon name="lock" size={11} /> {t('Confidentielle')}</span>{/if}
                {#if m.correlated}<span class="pill" title={t('Compte rendu corrélé')}><Icon name="link2" size={11} /> {t('Corrélée')}</span>{/if}
                {#if m.open_actions}<span class="pill acc" title={t('Actions ouvertes')}><Icon name="actions" size={11} /> {tn(m.open_actions, '{n} action', '{n} actions')}</span>{/if}
                {#if m.status === 'processing'}<span class="pill">{t('Traitement…')}</span>{/if}
                {#if m.status === 'error'}<span class="pill err" title={t('Le compte rendu n’a pas pu être rédigé')}><Icon name="warn" size={11} /> {t('Erreur')}</span>{/if}
              </div>
              {#if m.snippet}
                <p class="snippet">{@html highlight(cleanSnippet(m.snippet, query), query)}</p>
              {/if}
            </a>
          </div>
        {/each}
      {/each}
      {#if more && list.length}
        <button class="btn ghost sm older" onclick={loadMore} disabled={loadingMore}>{t('Afficher les réunions plus anciennes')}</button>
      {/if}
    </div>
  </section>

  <PlanDialog bind:open={planOpen} />
  <BulkDeleteDialog bind:request={bulk} ondone={deleted} />

  <section class="detailpane" aria-label={t('Détail de la réunion')}>
    {#if selected}
      {#key selected}
        <MeetingDetail id={selected} />
      {/key}
    {:else}
      <div class="empty full">
        <Icon name="meetings" size={26} stroke={1.5} />
        <h2>{t('Sélectionnez une réunion')}</h2>
        {#if prefs.slashSearch}
          <p class="small"><Translated text={t('Utilisez {slash} pour chercher, {arrows} pour parcourir la liste.')}>{#snippet slash()}<kbd>/</kbd>{/snippet}{#snippet arrows()}<kbd>↑</kbd> <kbd>↓</kbd>{/snippet}</Translated></p>
        {:else}
          <p class="small"><Translated text={t('Utilisez {arrows} pour parcourir la liste.')}>{#snippet arrows()}<kbd>↑</kbd> <kbd>↓</kbd>{/snippet}</Translated></p>
        {/if}
      </div>
    {/if}
  </section>
</div>

<style>
  .upcoming { display: flex; flex-direction: column; gap: 4px; margin-bottom: 10px; padding-bottom: 8px; border-bottom: 1px solid var(--line); }
  .uphead { align-items: center; }
  .mitem.event { cursor: default; }
  .mitem.event .meta { align-items: center; }
  .upempty { padding: 4px 12px 6px; }
  .cal { align-self: flex-start; margin: 2px 6px 4px; }
  .split { display: grid; grid-template-columns: minmax(290px, 340px) 1fr; height: 100%; }
  .listpane { display: flex; flex-direction: column; min-height: 0; border-right: 1px solid var(--line); background: var(--bg); }
  .lhead { padding: 20px 16px 12px; display: flex; flex-direction: column; gap: 12px; }
  .lhead h1 { font-size: var(--fs-h2); }
  .btn.on { background: var(--accent-soft); color: var(--accent-text); }
  .searchbox {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 32px;
    padding: 0 6px 0 10px;
    border-radius: 9px;
    background: var(--surface);
    border: 1px solid var(--field-border);
    box-shadow: var(--shadow-xs);
    color: var(--text-3);
    transition: border-color var(--t-fast) var(--ease), box-shadow var(--t-fast) var(--ease);
  }
  .searchbox:focus-within { border-color: var(--focus); box-shadow: var(--field-ring); }
  .searchbox input { flex: 1; min-width: 0; border: 0; outline: 0; background: transparent; color: var(--text); font: inherit; }
  .searchbox input::-webkit-search-cancel-button { opacity: 0.5; }
  .filters { display: flex; flex-direction: column; gap: 8px; padding: 10px 12px; border-radius: 10px; background: var(--surface); border: 1px solid var(--line); animation: appear var(--t) var(--ease); }
  .frow { display: flex; align-items: center; gap: 8px; }
  .frow > span:first-child { width: 76px; flex: none; }
  .frow .input { height: 28px; font-size: 12.5px; }

  .mlist { flex: 1; min-height: 0; padding: 0 10px 16px; border-top: 1px solid var(--line); }
  .day { padding: 16px 8px 6px; }
  .older { display: flex; margin: 10px auto 0; }
  .mitem {
    display: block;
    padding: 10px 12px;
    border-radius: 10px;
    text-decoration: none;
    color: inherit;
    margin-bottom: 2px;
    position: relative;
    transition: background var(--t-fast) var(--ease), box-shadow var(--t-fast) var(--ease);
    animation: appear var(--t) var(--ease) both;
  }
  .mitem:hover { background: var(--hover); }
  /* Checkbox of a row: shown on hover or focus, and on every row while some are checked. */
  .mrow { position: relative; }
  .mrow .mitem { padding-left: 34px; }
  .pick { position: absolute; left: 11px; top: 13px; z-index: 1; opacity: 0; transition: opacity var(--t-fast) var(--ease); }
  .mrow:hover .pick, .pick:focus-visible, .pick:checked, .selecting .pick { opacity: 1; }
  .mitem.sel {
    background: var(--surface);
    box-shadow: 0 0 0 1px var(--accent-line), var(--shadow-md);
  }
  .mitem.sel::before {
    content: '';
    position: absolute;
    left: 0;
    top: 12px;
    bottom: 12px;
    width: 3px;
    border-radius: 0 3px 3px 0;
    background: var(--accent);
  }
  .mitem:focus-visible { outline-offset: -2px; }
  .title { font-weight: 600; font-size: 13.5px; letter-spacing: -0.005em; }
  .when { font-size: var(--fs-meta); color: var(--text-3); font-variant-numeric: tabular-nums; }
  .top { gap: 8px; }
  .meta { gap: 6px; color: var(--text-3); font-size: var(--fs-meta); margin-top: 4px; flex-wrap: wrap; }
  .meta > span:first-child { margin-right: 2px; }
  .pill {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 19px;
    padding: 0 7px;
    border-radius: var(--r-pill);
    background: var(--surface-2);
    box-shadow: inset 0 0 0 1px var(--line);
    font-size: var(--fs-micro);
    font-weight: 500;
    color: var(--text-2);
  }
  .mitem.sel .pill { background: var(--bg); }
  .pill.acc { background: var(--accent-soft); color: var(--accent-text); box-shadow: none; }
  .pill.err { background: var(--err-soft); color: var(--err-text); box-shadow: none; }
  .snippet {
    margin-top: 6px;
    color: var(--text-2);
    font-size: 12.5px;
    line-height: 1.45;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .skel { padding: 18px 4px; display: flex; flex-direction: column; gap: 18px; }
  .skel-item { padding: 0 8px; }
  .skeleton.short { width: 34%; height: 10px; }

  .detailpane { min-width: 0; min-height: 0; height: 100%; background: var(--surface); }
  .empty.full { height: 100%; }

  /* Narrow window (text zoomed in): the list above the meeting, which keeps most of the height. */
  @media (max-width: 680px) {
    .split { grid-template-columns: minmax(0, 1fr); grid-template-rows: minmax(160px, 34%) minmax(360px, 1fr); }
    .listpane { border-right: 0; border-bottom: 1px solid var(--line); }
  }
</style>
