<script lang="ts">
  import AgentGate from '../lib/components/AgentGate.svelte';
  import { onMount, untrack } from 'svelte';
  import { api, onEvent, onResync } from '../lib/api';
  import { router, href, setQuery } from '../lib/router.svelte';
  import type { Request, SearchHit } from '../lib/types';
  import { cleanSnippet, debounce, highlight, requestAnnouncement, shortDate, time, dayLabel } from '../lib/format';
  import { prefs } from '../lib/prefs.svelte';
  import { toastError } from '../lib/ui.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import RequestCard from '../lib/components/RequestCard.svelte';
  import { SEARCH_LIMIT, dateRange, groupHits, searchCapped } from '../lib/group';
  import { projects, loadProjects } from '../lib/projects.svelte';
  import { t, tn } from '../lib/i18n.svelte';

  let query = $state(router.route.query.q ?? '');
  // Project filter (`?project=<id>`): the search, and a question to the AI, stay in its meetings.
  let projectId = $state(router.route.query.project ?? '');
  const scope = $derived(projectId ? Number(projectId) : undefined);
  let hits = $state<SearchHit[]>([]);
  let searched = $state('');
  let aiReq = $state<Request | null>(null);
  /** Read out by screen readers when the AI answers or fails (#289). */
  let aiAnnouncement = $state('');
  let input: HTMLInputElement | undefined = $state();

  // Each call to `run` takes a number: an answer (hits or error) is only shown if no newer
  // search, other query or other project, started meanwhile. An older, slower one is dropped.
  let seq = 0;
  async function run() {
    // Recherche différée arrivée après avoir quitté la page : ne pas toucher à l'URL.
    if (router.route.path !== '/search') return;
    const my = ++seq;
    const q = query.trim();
    setQuery({ q: q || null, project: projectId || null });
    if (!q) {
      hits = [];
      searched = '';
      return;
    }
    try {
      const h = await api.search(q, scope);
      if (my !== seq) return;
      hits = h;
      searched = q;
    } catch (e) {
      if (my === seq) toastError(e);
    }
  }
  const runSoon = debounce(run, 200);

  // `/search?request=<id>` (menu bar menu, quick panel): answer to a request made outside a
  // meeting. Followed even when the page is already open.
  async function showRequest(id: string) {
    try {
      const r = (await api.recentRequests(200)).find((x) => x.id === id);
      if (r && router.route.query.request === id) aiReq = r;
    } catch (e) {
      toastError(e);
    }
  }
  $effect(() => {
    const id = router.route.query.request;
    if (id) untrack(() => showRequest(id));
  });

  onMount(() => {
    if (!projects.loaded) loadProjects();
    if (query) run();
    input?.focus();
    const uns = [
      onEvent('steno://request', (r) => {
        if (aiReq && r.id === aiReq.id) {
          aiAnnouncement = requestAnnouncement(aiReq, r) ?? aiAnnouncement;
          aiReq = r;
        }
      }),
      // The answer may have arrived while the event stream was down.
      onResync(() => void refreshAiReq()),
    ];
    return () => uns.forEach((u) => u());
  });

  async function refreshAiReq() {
    const id = aiReq?.id;
    if (!id) return;
    try {
      const r = (await api.recentRequests(200)).find((x) => x.id === id);
      if (r && aiReq?.id === id) {
        aiAnnouncement = requestAnnouncement(aiReq, r) ?? aiAnnouncement;
        aiReq = r;
      }
    } catch {
      // The next event or reconnection updates it.
    }
  }

  function closeAi() {
    aiReq = null;
    if (router.route.query.request) setQuery({ request: null });
  }

  // A question being sent: a second click before the core answers would queue it twice.
  let sending = $state(false);
  async function askAi() {
    const q = query.trim();
    if (!q || sending) return;
    sending = true;
    try {
      aiReq = await api.askHistory(q, scope);
      // Refused at once (read-only policy, confidential project): said now, not again on its event.
      aiAnnouncement = requestAnnouncement(undefined, aiReq) ?? '';
    } catch (e) {
      toastError(e);
    } finally {
      sending = false;
    }
  }

  const groups = $derived(groupHits(hits));
  const range = $derived(dateRange(groups));
  const capped = $derived(searchCapped(hits));
  // Said by screen readers once a search answered (`searched` and `hits` change together).
  const resultsStatus = $derived(
    !searched
      ? ''
      : hits.length
        ? `${tn(hits.length, '{n} résultat', '{n} résultats')} ${tn(groups.length, 'dans {n} réunion', 'dans {n} réunions')}`
        : t('Aucun résultat pour « {q} ».', { q: searched }),
  );

  /**
   * A report excerpt opens the report, a note the notes; a sentence opens the transcript at that
   * sentence, an extract at its first one.
   */
  function hitLink(meetingId: string, h: SearchHit): string {
    if (h.kind === 'report') return href(`/meetings/${meetingId}?tab=report`);
    if (h.kind === 'note') return href(`/meetings/${meetingId}?tab=notes`);
    return href(`/meetings/${meetingId}?tab=transcript${h.segment_id != null ? `&segment=${h.segment_id}` : ''}`);
  }
</script>

<div class="page scroll">
  <div class="inner">
    <header class="head">
      <h1>{t('Recherche')}</h1>
      <p class="muted small">{t('Transcriptions, comptes rendus, notes et extraits de toutes vos réunions.')}</p>
    </header>
    <form class="bar row" onsubmit={(e) => { e.preventDefault(); run(); }}>
      <label class="searchbox grow">
        <Icon name="search" size={17} />
        <input
          bind:this={input}
          data-search
          type="search"
          bind:value={query}
          oninput={runSoon}
          placeholder={t('Mot, ticket (APP-1234), service, personne…')}
          aria-label={t('Rechercher dans toutes les réunions')}
        />
        {#if prefs.slashSearch}<kbd>/</kbd>{/if}
      </label>
      {#if projects.list.length}
        <select class="input projsel" bind:value={projectId} onchange={run} aria-label={t('Projet')}>
          <option value="">{t('Tous les projets')}</option>
          {#each projects.list as p (p.id)}<option value={String(p.id)}>{p.name}</option>{/each}
        </select>
      {/if}
      <AgentGate align="end">
        {#snippet children(off)}
          <button type="button" class="btn aibtn" onclick={askAi} disabled={off || !query.trim() || sending} title={off ? undefined : t('Poser la question à l’agent IA, qui lit l’historique via le serveur MCP Sténo')}>
            <Icon name="ask" size={15} />{t('Demander à l’IA')}
          </button>
        {/snippet}
      </AgentGate>
    </form>

    <p class="sr-only" role="status" data-request-status>{aiAnnouncement}</p>
    {#if aiReq}
      <section class="ai">
        <div class="row"><h2 class="label grow">{t('Réponse de l’IA')}</h2><button class="btn ghost sm icon" onclick={closeAi} aria-label={t('Fermer la réponse')}><Icon name="x" size={13} /></button></div>
        <RequestCard req={aiReq} />
      </section>
    {/if}

    <p class="sr-only" role="status">{resultsStatus}</p>
    {#if searched}
      <p class="faint small count tnum">{tn(hits.length, '{n} résultat', '{n} résultats')} {tn(groups.length, 'dans {n} réunion', 'dans {n} réunions')}</p>
      {#if capped}<p class="faint small count">{t('Seuls les {n} résultats les plus pertinents de chaque type sont affichés : affinez la recherche pour voir les autres.', { n: SEARCH_LIMIT })}</p>{/if}
    {/if}

    {#each groups as g (g.id)}
      <section class="group">
        <a class="gtitle row" href={href(`/meetings/${g.id}`)}>
          <span class="gic" aria-hidden="true"><Icon name="meetings" size={14} /></span>
          <span class="grow ellipsis">{g.title ?? t('Réunion sans titre')}</span>
          <span class="faint small tnum">{dayLabel(g.started_at)} · {time(g.started_at)}</span>
          <Icon name="chevron" size={13} />
        </a>
        <ul>
          {#each g.hits as h, i (i)}
            <li>
              <a class="hit" href={hitLink(g.id, h)}>
                <span class="kind" class:rep={h.kind !== 'segment'}>{h.kind === 'report' ? t('Compte rendu') : h.kind === 'note' ? t('Note') : h.kind === 'extract' ? t('Extrait') : h.ts ? time(h.ts) : t('Transcription')}</span>
                <span class="snip">{@html highlight(cleanSnippet(h.snippet, searched), searched)}</span>
              </a>
            </li>
          {/each}
        </ul>
      </section>
    {:else}
      {#if searched}
        <div class="empty">
          <Icon name="search" size={24} stroke={1.5} />
          <p>{t('Aucun résultat pour « {q} ».', { q: searched })}</p>
          <p class="small">{t('Essayez « Demander à l’IA » pour une question formulée.')}</p>
        </div>
      {:else}
        <div class="empty">
          <Icon name="search" size={24} stroke={1.5} />
          <p>{t('Recherche plein texte dans toutes les transcriptions et tous les comptes rendus.')}</p>
          <p class="small">{t('Les phrases privées ne sont jamais indexées dans les résultats.')}</p>
        </div>
      {/if}
    {/each}
    {#if range}<p class="faint tiny tnum">{t('Dates : {from} → {to}', { from: shortDate(range.from), to: shortDate(range.to) })}</p>{/if}
  </div>
</div>

<style>
  .projsel { width: auto; max-width: 200px; }
  .page { height: 100%; }
  .inner { max-width: 860px; padding: 32px 40px 56px; }
  .head { display: flex; flex-direction: column; gap: 4px; }
  .bar { gap: 10px; margin: 18px 0 22px; }
  .searchbox {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 44px;
    padding: 0 10px 0 14px;
    border-radius: 12px;
    background: var(--surface);
    border: 1px solid var(--field-border);
    box-shadow: var(--shadow-md);
    color: var(--text-3);
    transition: border-color var(--t-fast) var(--ease), box-shadow var(--t-fast) var(--ease), color var(--t-fast) var(--ease);
  }
  .searchbox:focus-within { border-color: var(--focus); box-shadow: var(--field-ring), var(--shadow-md); color: var(--accent-text); }
  .searchbox input { flex: 1; border: 0; outline: 0; background: transparent; font: inherit; font-size: 15px; color: var(--text); }
  .searchbox input::placeholder { color: var(--text-3); }
  .aibtn { height: 44px; padding: 0 16px; border-radius: 12px; background: var(--accent-soft); color: var(--accent-text); border-color: transparent; box-shadow: none; }
  .aibtn:hover:not(:disabled) { background: var(--accent-soft-2); border-color: transparent; }
  .ai { margin-bottom: 24px; animation: appear var(--t) var(--ease); }
  .ai .label { margin-bottom: 8px; }
  .count { margin-bottom: 10px; }
  .group {
    margin-bottom: 14px;
    border: 1px solid var(--line);
    border-radius: var(--radius-lg);
    background: var(--surface);
    box-shadow: var(--shadow-sm);
    overflow: hidden;
    animation: appear var(--t) var(--ease) both;
  }
  .gtitle { padding: 11px 14px; font-weight: 600; text-decoration: none; color: inherit; border-bottom: 1px solid var(--line); gap: 10px; transition: background var(--t-fast) var(--ease); }
  .gtitle > :global(.icon:last-child) { color: var(--text-3); }
  .gtitle:hover { background: var(--hover); }
  .gic { width: 26px; height: 26px; border-radius: 8px; display: grid; place-items: center; background: var(--accent-soft); color: var(--accent-text); flex: none; }
  ul { list-style: none; margin: 0; padding: 6px 0; }
  .hit { display: grid; grid-template-columns: 104px 1fr; gap: 12px; padding: 7px 14px; text-decoration: none; color: inherit; transition: background var(--t-fast) var(--ease); }
  .hit:hover { background: var(--hover); }
  .kind {
    justify-self: start;
    height: 20px;
    padding: 0 8px;
    border-radius: var(--r-pill);
    display: inline-flex;
    align-items: center;
    font-size: var(--fs-micro);
    font-weight: 500;
    color: var(--text-2);
    background: var(--surface-2);
    font-variant-numeric: tabular-nums;
    margin-top: 1px;
  }
  .kind.rep { background: var(--accent-soft); color: var(--accent-text); }
  .snip { line-height: 1.55; color: var(--text-2); font-size: 13.5px; }
</style>
