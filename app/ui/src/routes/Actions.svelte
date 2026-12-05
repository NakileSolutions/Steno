<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { api, onEvent } from '../lib/api';
  import { href } from '../lib/router.svelte';
  import type { Action, ActionFilter, Decision } from '../lib/types';
  import { dayLabel, shortDate } from '../lib/format';
  import { refocusList, toastError } from '../lib/ui.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import { isOverdue } from '../lib/group';
  import { initial, ownerName, speakerColor, speakerName } from '../lib/components/speakers';
  import { t } from '../lib/i18n.svelte';
  import { pickable, projects } from '../lib/projects.svelte';
  import { roving } from '../lib/roving';

  let view = $state<'actions' | 'decisions'>('actions');
  let status = $state<'open' | 'done' | 'all'>('open');
  let owner = $state('');
  let from = $state('');
  let to = $state('');
  let project = $state('');
  let actions = $state<Action[]>([]);
  let allOwners = $state<string[]>([]);
  let decisions = $state<Decision[]>([]);

  // Quick filter changes: only the answer to the last request is shown.
  let actionsSeq = 0;
  let decisionsSeq = 0;
  async function loadActions() {
    const my = ++actionsSeq;
    const f: ActionFilter = {};
    if (status !== 'all') f.status = status;
    if (owner) f.owner = owner;
    if (from) f.from = from;
    if (to) f.to = to;
    if (project) f.projectId = Number(project);
    try {
      const list = await api.listActions(f);
      if (my === actionsSeq) actions = list;
    } catch (e) {
      toastError(e);
    }
  }
  async function loadDecisions() {
    const my = ++decisionsSeq;
    try {
      const decs = await api.listDecisions(from || undefined, project ? Number(project) : undefined);
      if (my === decisionsSeq) decisions = decs.filter((d) => !to || d.created_at.slice(0, 10) <= to);
    } catch (e) {
      toastError(e);
    }
  }
  /** Everyone who owns an action, whatever the filters. */
  async function loadOwners() {
    try {
      const all = await api.listActions({});
      allOwners = [...new Set(all.map((a) => a.owner).filter(Boolean) as string[])].sort();
    } catch (e) {
      toastError(e);
    }
  }

  $effect(() => {
    void [status, owner, from, to, project];
    loadActions();
  });
  $effect(() => {
    void [from, to, project];
    loadDecisions();
  });
  onMount(() => {
    loadOwners();
    return onEvent('steno://meetings', () => { loadActions(); loadDecisions(); loadOwners(); });
  });

  const title = (item: Action | Decision) => item.meeting_title ?? t('Réunion');

  let list: HTMLUListElement | undefined = $state();
  let statusFilter: HTMLSelectElement | undefined = $state();
  let announcement = $state('');

  /** Said by the status region; emptied first so that the same message twice is read twice. */
  async function announce(message: string) {
    announcement = '';
    await tick();
    announcement = message;
  }

  async function toggle(a: Action, done: boolean) {
    try {
      await api.setActionStatus(a.id, done ? 'done' : 'open');
      a.status = done ? 'done' : 'open';
      announce(done ? t('Action marquée comme faite.') : t('Action rouverte.'));
      if (status === 'all') return;
      // The row leaves the filtered list shortly after: the focus goes on to the next action
      // instead of falling back to the top of the window (issue #291).
      const index = actions.indexOf(a);
      setTimeout(async () => {
        await loadActions();
        await refocusList(list, 'input.tick', index, statusFilter);
      }, 600);
    } catch (e) {
      toastError(e);
    }
  }
  const overdue = (a: Action) => isOverdue(a);
</script>

<div class="page scroll">
  <div class="inner">
    <div class="row head">
      <h1 class="grow">{t('Décisions & actions')}</h1>
      <div class="seg-ctl" role="tablist" aria-label={t('Affichage')} use:roving>
        <button id="atab-actions" role="tab" aria-selected={view === 'actions'} aria-controls="apanel" onclick={() => (view = 'actions')}>{t('Actions')}</button>
        <button id="atab-decisions" role="tab" aria-selected={view === 'decisions'} aria-controls="apanel" onclick={() => (view = 'decisions')}>{t('Décisions')}</button>
      </div>
    </div>

    <div id="apanel" role="tabpanel" aria-labelledby="atab-{view}">

    <div class="filters row wrap">
      {#if view === 'actions'}
        <select class="input" bind:value={status} bind:this={statusFilter} aria-label={t('Statut')}>
          <option value="open">{t('À faire')}</option>
          <option value="done">{t('Faites')}</option>
          <option value="all">{t('Toutes')}</option>
        </select>
        <select class="input" bind:value={owner} aria-label={t('Personne')}>
          <option value="">{t('Toutes les personnes')}</option>
          {#each allOwners as o}<option value={o}>{speakerName(o, [])}</option>{/each}
        </select>
      {/if}
      {#if projects.list.length}
        <select class="input" bind:value={project} aria-label={t('Projet')}>
          <option value="">{t('Tous les projets')}</option>
          {#each pickable(projects.list, project ? Number(project) : null) as p (p.id)}<option value={String(p.id)}>{p.name}</option>{/each}
        </select>
      {/if}
      <label class="row small faint dl">{t('Du')} <input class="input" type="date" bind:value={from} /></label>
      <label class="row small faint dl">{t('au')} <input class="input" type="date" bind:value={to} /></label>
      {#if owner || from || to || project}
        <button class="btn ghost sm" onclick={() => { owner = ''; from = ''; to = ''; project = ''; }}><Icon name="x" size={12} />{t('Effacer les filtres')}</button>
      {/if}
    </div>

    <p class="sr-only" role="status">{announcement}</p>
    {#if view === 'actions'}
      {#if actions.length}
        <ul class="list" bind:this={list}>
          {#each actions as a (a.id)}
            <li class:done={a.status === 'done'}>
              <input class="tick" type="checkbox" checked={a.status === 'done'} onchange={(e) => toggle(a, e.currentTarget.checked)} aria-label={t('Fait : {text}', { text: a.text })} />
              <div class="grow">
                <p class="txt">{a.text}</p>
                <p class="sub small">
                  <a href={href(`/meetings/${a.meeting_id}`)}><Icon name="meetings" size={12} />{title(a)}</a>
                  {#if a.meeting_started_at}<span class="sep">·</span>{dayLabel(a.meeting_started_at)}{/if}
                </p>
              </div>
              <span class="owner">{#if a.owner}<span class="avatar xs" style="--c: {speakerColor(a.owner)}" aria-hidden="true">{initial(ownerName(a))}</span>{/if}{ownerName(a)}</span>
              <span class="due" class:late={overdue(a)} class:none={!a.due}>{#if overdue(a)}<Icon name="warn" size={11} /><span class="sr-only">{t('En retard :')}</span>{/if}{a.due ? shortDate(a.due) : ''}</span>
            </li>
          {/each}
        </ul>
      {:else}
        <div class="empty"><Icon name="check" size={24} stroke={1.5} /><p>{status === 'open' ? t('Aucune action en attente.') : t('Aucune action.')}</p></div>
      {/if}
    {:else}
      {#if decisions.length}
        <ul class="list">
          {#each decisions as d (d.id)}
            <li class:replaced={!!d.replaced_in}>
              <span class="bullet" aria-hidden="true"><Icon name={d.replaced_in ? 'swap' : 'check'} size={11} stroke={2.2} /></span>
              <div class="grow">
                <p class="txt">{d.text}</p>
                <p class="sub small"><a href={href(`/meetings/${d.meeting_id}`)}><Icon name="meetings" size={12} />{title(d)}</a><span class="sep">·</span>{dayLabel(d.created_at)}</p>
                {#if d.replaced_in}<p class="sub small">{t('Remplacée par : {text}', { text: d.replaced_by ?? '' })}</p>{/if}
              </div>
            </li>
          {/each}
        </ul>
      {:else}
        <div class="empty"><Icon name="actions" size={24} stroke={1.5} /><p>{t('Aucune décision sur la période.')}</p></div>
      {/if}
    {/if}
    </div>
  </div>
</div>

<style>
  .page { height: 100%; }
  .inner { max-width: 900px; padding: 32px 40px 56px; }
  .head { margin-bottom: 18px; }
  .filters { gap: 8px; margin-bottom: 16px; }
  .filters .input { width: auto; height: 30px; font-size: 12.5px; }
  .filters .dl { gap: 6px; }
  .list {
    list-style: none;
    margin: 0;
    padding: 4px 0;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-sm);
    overflow: hidden;
  }
  .list li { display: flex; align-items: flex-start; gap: 14px; padding: 12px 16px; border-top: 1px solid var(--line); transition: background var(--t-fast) var(--ease); animation: appear var(--t) var(--ease) both; }
  .list li:first-child { border-top: 0; }
  .list li:hover { background: var(--hover); }
  .list li > input { margin-top: 1px; }
  .txt { font-size: var(--fs-body); line-height: 1.45; }
  li.replaced .txt { color: var(--text-3); text-decoration: line-through; }
  li.replaced .bullet { background: var(--surface-2); color: var(--text-3); }
  li.done .txt { color: var(--text-3); text-decoration: line-through; text-decoration-color: var(--line-strong); }
  .sub { color: var(--text-3); margin-top: 3px; display: flex; align-items: center; gap: 0; flex-wrap: wrap; }
  .sub a { color: var(--text-2); text-decoration: none; display: inline-flex; align-items: center; gap: 5px; }
  .sub a :global(.icon) { color: var(--text-3); }
  .sub a:hover { color: var(--accent-text); }
  .sep { margin: 0 6px; }
  .owner { display: inline-flex; align-items: center; gap: 7px; min-width: 110px; justify-content: flex-end; color: var(--text-2); font-size: 12.5px; padding-top: 1px; }
  .avatar.xs { width: 20px; height: 20px; font-size: 10px; }
  .due { min-width: 64px; height: 22px; display: inline-grid; place-items: center; padding: 0 8px; border-radius: var(--r-pill); background: var(--surface-2); color: var(--text-2); font-size: var(--fs-meta); font-variant-numeric: tabular-nums; }
  .due.none { background: transparent; }
  .due.late { display: inline-flex; align-items: center; justify-content: center; gap: 3px; background: var(--warn-soft); color: var(--warn-text); font-weight: 600; }
  .bullet { width: 20px; height: 20px; border-radius: 50%; display: grid; place-items: center; background: var(--ok-soft); color: var(--ok); flex: none; margin-top: 1px; }
</style>
