<script lang="ts">
  // Onglet Projets : liste à gauche, page du projet à droite (`#/projects/<id>?tab=…`).
  import { onMount, untrack } from 'svelte';
  import { router, href, navigate } from '../lib/router.svelte';
  import { api, onEvent } from '../lib/api';
  import type { ProjectSuggestion } from '../lib/types';
  import SuggestionDialog from '../lib/components/SuggestionDialog.svelte';
  import { projects, loadProjects } from '../lib/projects.svelte';
  import { relDay, upcomingDay } from '../lib/format';
  import { promptDialog, toast, toastError } from '../lib/ui.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import ProjectDetail from './ProjectDetail.svelte';
  import { t, tn } from '../lib/i18n.svelte';
  import { createSelection, escapeClears } from '../lib/selection.svelte';
  import SelectionBar from '../lib/components/SelectionBar.svelte';
  import BulkDeleteDialog, { type BulkDeleteRequest } from '../lib/components/BulkDeleteDialog.svelte';
  import { askShareSelection } from '../lib/stenoFiles.svelte';

  let showArchived = $state(false);
  const selected = $derived(router.route.parts[1] ? Number(router.route.parts[1]) : null);
  const list = $derived(projects.list.filter((p) => showArchived || !p.archived || p.id === selected));
  const archivedCount = $derived(projects.list.filter((p) => p.archived).length);

  // Selection of several projects (rows shown only), then an action on all of them.
  const selection = createSelection<number>();
  const shown = $derived(list.map((p) => p.id));
  $effect(() => {
    const rows = shown;
    untrack(() => selection.keep(rows));
  });
  let bulk = $state<BulkDeleteRequest | null>(null);
  const selectedNames = () => Object.fromEntries(list.filter((p) => selection.has(p.id)).map((p) => [String(p.id), p.name]));
  function askDelete() {
    bulk = { kind: 'projects', ids: [...selection.ids], names: selectedNames() };
  }
  function askShare() {
    askShareSelection({ projectIds: [...selection.ids] }, selectedNames());
  }
  async function deleted(ids: (string | number)[]) {
    selection.clear();
    if (selected !== null && ids.includes(selected)) navigate('/projects');
    await loadProjects();
  }

  // Projets suggérés à partir de l'historique (titres récurrents, réunions sans projet).
  let suggestions = $state<ProjectSuggestion[]>([]);
  let reviewing = $state<ProjectSuggestion | null>(null);
  async function loadSuggestions() {
    try {
      suggestions = await api.suggestProjects();
    } catch {
      suggestions = [];
    }
  }
  onMount(() => {
    loadSuggestions();
    return onEvent('steno://meetings', loadSuggestions);
  });
  async function dismiss(s: ProjectSuggestion) {
    try {
      await api.dismissProjectSuggestion(s.key);
      suggestions = suggestions.filter((x) => x.key !== s.key);
    } catch (e) {
      toastError(e);
    }
  }

  let importInput: HTMLInputElement | undefined = $state();
  async function importTemplate(list: FileList | null) {
    const f = list?.[0];
    if (!f) return;
    try {
      const p = await api.importProject(await f.text());
      await loadProjects();
      toast(t('Projet « {name} » créé à partir du modèle.', { name: p.name }));
      navigate(`/projects/${p.id}?tab=context`);
    } catch (e) {
      toastError(e);
    } finally {
      if (importInput) importInput.value = '';
    }
  }

  async function create() {
    const name = await promptDialog({
      title: t('Nouveau projet'),
      message: t('Un projet regroupe des réunions : comité hebdomadaire, suivi d’un client, chantier… Son contexte et son format de compte rendu servent à chacune.'),
      placeholder: t('Nom du projet (ex. Refonte Nova)'),
      label: t('Nom du projet'),
      confirm: t('Créer'),
    });
    if (name === null || !name.trim()) return;
    try {
      const p = await api.createProject(name.trim());
      await loadProjects();
      navigate(`/projects/${p.id}?tab=context`);
    } catch (e) {
      toastError(e);
    }
  }

  function listKeydown(e: KeyboardEvent) {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    const links = [...document.querySelectorAll<HTMLAnchorElement>('.plist a.pitem')];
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
  <section class="listpane" aria-label={t('Liste des projets')}>
    <header class="lhead">
      <div class="row">
        <h1 class="grow">{t('Projets')}</h1>
        <button class="btn sm ghost icon" onclick={() => importInput?.click()} title={t('Importer un modèle de projet (TOML)')} aria-label={t('Importer un modèle de projet')}><Icon name="download" size={14} /></button>
        <input bind:this={importInput} type="file" accept=".toml,text/plain" hidden onchange={(e) => importTemplate(e.currentTarget.files)} />
        <button class="btn sm" onclick={create}><Icon name="plus" size={13} />{t('Nouveau projet')}</button>
      </div>
      {#if archivedCount}
        <label class="check small"><input type="checkbox" bind:checked={showArchived} /> {tn(archivedCount, 'Afficher le projet archivé', 'Afficher les {n} projets archivés')}</label>
      {/if}
    </header>

    {#if selection.size}
      <SelectionBar
        count={selection.size}
        total={shown.length}
        label={tn(selection.size, '{n} projet sélectionné', '{n} projets sélectionnés')}
        onall={(on) => selection.all(shown, on)}
        onclear={selection.clear}
        onshare={askShare}
        ondelete={askDelete}
      />
    {/if}

    <!-- svelte-ignore a11y_no_static_element_interactions (delegated arrow keys of the focused links inside the list) -->
    <div class="plist scroll" class:selecting={selection.size > 0} onkeydown={listKeydown}>
      {#if suggestions.length}
        <section class="sugg" aria-label={t('Projets suggérés')}>
          <h2 class="label">{t('Suggérés d’après vos réunions')}</h2>
          {#each suggestions.slice(0, 5) as s (s.key)}
            <div class="scard">
              <div class="grow">
                <p class="sname ellipsis">{s.name}</p>
                <p class="small faint">{tn(s.meetings.length, '{n} réunion', '{n} réunions')} · {relDay(s.meetings[0].started_at)}{#if s.project_id} · {t('projet existant')}{/if}</p>
              </div>
              <button class="btn sm" onclick={() => (reviewing = s)}>{s.project_id ? t('Ajouter') : t('Créer')}</button>
              <button class="btn ghost sm icon" onclick={() => dismiss(s)} title={t('Ne plus proposer')} aria-label={t('Ne plus proposer « {name} »', { name: s.name })}><Icon name="x" size={13} /></button>
            </div>
          {/each}
        </section>
      {/if}
      {#if !projects.loaded}
        <div class="skel" aria-hidden="true">
          {#each [0, 1, 2] as k (k)}
            <div class="skel-item"><span class="skeleton" style="width: {60 - k * 10}%"></span></div>
          {/each}
        </div>
      {:else if !list.length && projects.list.length}
        <!-- Only archived projects: say so, rather than pitch a first project (a duplicate). -->
        <div class="empty">
          <Icon name="project" size={24} stroke={1.5} />
          <p>{tn(archivedCount, 'Votre projet est archivé.', 'Tous vos projets sont archivés.')}</p>
          <button class="btn sm" onclick={() => (showArchived = true)}>{tn(archivedCount, 'Afficher le projet archivé', 'Afficher les {n} projets archivés')}</button>
        </div>
      {:else if !list.length}
        <div class="empty">
          <Icon name="project" size={24} stroke={1.5} />
          <p>{t('Aucun projet pour l’instant.')}</p>
          <p class="small faint">{t('Regroupez les réunions d’un même sujet pour retrouver leurs comptes rendus, décisions et actions au même endroit.')}</p>
          <button class="btn sm primary" onclick={create}><Icon name="plus" size={13} />{t('Créer un projet')}</button>
        </div>
      {/if}
      {#each list as p (p.id)}
        <div class="prow">
          <input
            type="checkbox"
            class="pick"
            checked={selection.has(p.id)}
            onchange={(e) => selection.toggle(p.id, e.currentTarget.checked)}
            aria-label={t('Sélectionner « {title} »', { title: p.name })}
          />
          <a class="pitem" class:sel={selected === p.id} href={href(`/projects/${p.id}`)} aria-current={selected === p.id ? 'true' : undefined}>
            <div class="row top">
              <span class="title grow ellipsis">{p.name}</span>
              {#if p.last_meeting_at}<span class="when" title={t('Dernière réunion')}><span class="sr-only">{t('Dernière réunion :')}</span> {relDay(p.last_meeting_at)}</span>{/if}
            </div>
            <div class="row meta">
              <span>{tn(p.meeting_count, '{n} réunion', '{n} réunions')}</span>
              {#if p.open_actions}<span class="pill acc"><Icon name="actions" size={11} /> {tn(p.open_actions, '{n} action', '{n} actions')}</span>{/if}
              {#if p.next_meeting_at}<span class="pill" title={t('Prochaine réunion')}><Icon name="calendar" size={11} /><span class="sr-only">{t('Prochaine réunion :')}</span> {upcomingDay(p.next_meeting_at)}</span>{/if}
              {#if p.archived}<span class="pill">{t('Archivé')}</span>{/if}
            </div>
          </a>
        </div>
      {/each}
    </div>
  </section>

  <SuggestionDialog bind:suggestion={reviewing} ondone={loadSuggestions} />
  <BulkDeleteDialog bind:request={bulk} ondone={deleted} />

  <section class="detailpane" aria-label={t('Détail du projet')}>
    {#if selected}
      {#key selected}
        <ProjectDetail id={selected} />
      {/key}
    {:else}
      <div class="empty full">
        <Icon name="project" size={26} stroke={1.5} />
        <h2>{t('Sélectionnez un projet')}</h2>
        <p class="small">{t('Ses réunions, comptes rendus, actions en attente et son contexte de base.')}</p>
      </div>
    {/if}
  </section>
</div>

<style>
  .split { display: grid; grid-template-columns: minmax(270px, 320px) 1fr; height: 100%; }
  .listpane { display: flex; flex-direction: column; min-height: 0; border-right: 1px solid var(--line); background: var(--bg); }
  .lhead { padding: 20px 16px 12px; display: flex; flex-direction: column; gap: 10px; }
  .lhead h1 { font-size: var(--fs-h2); }
  .plist { flex: 1; min-height: 0; padding: 8px 10px 16px; border-top: 1px solid var(--line); }
  .sugg { display: flex; flex-direction: column; gap: 4px; margin-bottom: 10px; padding-bottom: 10px; border-bottom: 1px solid var(--line); }
  .sugg .label { padding: 6px 4px 4px; }
  .scard { display: flex; align-items: center; gap: 6px; padding: 8px 8px 8px 12px; border-radius: 10px; background: var(--surface); border: 1px dashed var(--line-strong); }
  .sname { font-weight: 600; font-size: 13px; }
  .pitem {
    display: block;
    padding: 10px 12px;
    border-radius: 10px;
    text-decoration: none;
    color: inherit;
    margin-bottom: 2px;
    position: relative;
    transition: background var(--t-fast) var(--ease), box-shadow var(--t-fast) var(--ease);
  }
  .pitem:hover { background: var(--hover); }
  /* Checkbox of a row: shown on hover or focus, and on every row while some are checked. */
  .prow { position: relative; }
  .prow .pitem { padding-left: 34px; }
  .pick { position: absolute; left: 11px; top: 13px; z-index: 1; opacity: 0; transition: opacity var(--t-fast) var(--ease); }
  .prow:hover .pick, .pick:focus-visible, .pick:checked, .selecting .pick { opacity: 1; }
  .pitem.sel { background: var(--surface); box-shadow: 0 0 0 1px var(--accent-line), var(--shadow-md); }
  .pitem.sel::before { content: ''; position: absolute; left: 0; top: 12px; bottom: 12px; width: 3px; border-radius: 0 3px 3px 0; background: var(--accent); }
  .pitem:focus-visible { outline-offset: -2px; }
  .title { font-weight: 600; font-size: 13.5px; }
  .when { font-size: var(--fs-meta); color: var(--text-3); }
  .top { gap: 8px; }
  .meta { gap: 6px; color: var(--text-3); font-size: var(--fs-meta); margin-top: 4px; flex-wrap: wrap; align-items: center; }
  .pill { display: inline-flex; align-items: center; gap: 4px; height: 19px; padding: 0 7px; border-radius: var(--r-pill); background: var(--surface-2); box-shadow: inset 0 0 0 1px var(--line); font-size: var(--fs-micro); font-weight: 500; color: var(--text-2); }
  .pill.acc { background: var(--accent-soft); color: var(--accent-text); box-shadow: none; }
  .empty { gap: 8px; text-align: center; }
  .skel { padding: 18px 4px; display: flex; flex-direction: column; gap: 18px; }
  .skel-item { padding: 0 8px; }
  .detailpane { min-width: 0; min-height: 0; height: 100%; background: var(--surface); }
  .empty.full { height: 100%; }

  /* Narrow window (text zoomed in): the list above the project, which keeps most of the height. */
  @media (max-width: 680px) {
    .split { grid-template-columns: minmax(0, 1fr); grid-template-rows: minmax(160px, 34%) minmax(360px, 1fr); }
    .listpane { border-right: 0; border-bottom: 1px solid var(--line); }
  }
</style>
