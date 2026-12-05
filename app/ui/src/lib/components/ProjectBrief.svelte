<script lang="ts">
  // Brief avant une réunion d'un projet, sans IA : actions ouvertes (en retard d'abord, avec la
  // vérification de l'agent), décisions et questions laissées par la dernière réunion.
  import { onMount } from 'svelte';
  import { api, onEvent } from '../api';
  import type { ActionCheck, ProjectBrief } from '../types';
  import { href } from '../router.svelte';
  import { dayLabel, shortDate } from '../format';
  import { isOverdue } from '../group';
  import { t, tk, tn } from '../i18n.svelte';
  import Icon from './Icon.svelte';
  import Markdown from './Markdown.svelte';
  import { ownerName } from './speakers';

  let { projectId, meetingId }: { projectId: number; meetingId?: string } = $props();

  const CHECK_LABEL: Record<ActionCheck['status'], string> = {
    done: tk('Semble faite'),
    in_progress: tk('En cours'),
    not_started: tk('Pas commencée'),
    unknown: tk('Rien trouvé'),
  };

  let brief = $state<ProjectBrief | null>(null);
  async function load() {
    try {
      brief = await api.projectBrief(projectId, meetingId);
    } catch {
      brief = null;
    }
  }
  onMount(() => {
    load();
    return onEvent('steno://meetings', load);
  });

  const actions = $derived(
    (brief?.actions ?? []).slice().sort((a, b) => Number(isOverdue(b)) - Number(isOverdue(a))),
  );
  const overdue = $derived(actions.filter((a) => isOverdue(a)).length);
  const dueLabel = (due: string) => (/^\d{4}-\d{2}-\d{2}/.test(due) ? shortDate(due) : due);
  const empty = $derived(!!brief && !brief.last_meeting && !brief.actions.length);
</script>

<section class="brief" aria-label={t('Brief avant la réunion')}>
  {#if !brief}
    <p class="small faint">{t('Chargement…')}</p>
  {:else if empty}
    <p class="small faint">{t('Rien à préparer : pas encore de réunion passée ni d’action ouverte dans ce projet.')}</p>
  {:else}
    {#if brief.last_meeting}
      <p class="small faint since">
        {t('Depuis la dernière réunion :')}
        <a href={href(`/meetings/${brief.last_meeting.id}`)}>{brief.last_meeting.title ?? t('Réunion sans titre')}</a>
        · {dayLabel(brief.last_meeting.started_at)}
      </p>
    {/if}

    <h3 class="bh">
      {t('Actions ouvertes')}
      {#if overdue}<span class="late">{tn(overdue, '{n} en retard', '{n} en retard')}</span>{/if}
    </h3>
    {#if actions.length}
      <ul class="items">
        {#each actions as a (a.id)}
          <li class:late={isOverdue(a)}>
            <span class="grow">{#if a.owner}<b>{ownerName(a)}</b> — {/if}{a.text}</span>
            {#if a.check}<span class="chk {a.check.status}" title={a.check.evidence}>{t(CHECK_LABEL[a.check.status])}</span>{/if}
            {#if a.due}<span class="due">{#if isOverdue(a)}<Icon name="warn" size={11} /><span class="sr-only">{t('En retard :')}</span>{/if}{dueLabel(a.due)}</span>{/if}
          </li>
        {/each}
      </ul>
    {:else}
      <p class="small faint">{t('Aucune action en attente.')}</p>
    {/if}

    {#if brief.decisions.length}
      <h3 class="bh">{t('Décidé la dernière fois')}</h3>
      <ul class="items">
        {#each brief.decisions as d (d.id)}
          <li><Icon name="check" size={12} /><span class="grow">{d.text}</span></li>
        {/each}
      </ul>
    {/if}

    {#if brief.questions.trim()}
      <h3 class="bh">{t('Questions restées ouvertes')}</h3>
      <Markdown source={brief.questions} compact />
    {/if}
  {/if}
</section>

<style>
  .brief { display: flex; flex-direction: column; gap: 6px; }
  .since a { color: var(--text-2); }
  .bh { display: flex; align-items: center; gap: 8px; font-size: 13px; font-weight: 600; margin-top: 8px; }
  .late { color: var(--danger, var(--warn)); }
  .bh .late { font-size: var(--fs-micro); font-weight: 600; padding: 1px 7px; border-radius: var(--r-pill); background: var(--warn-soft); }
  .items { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 4px; }
  .items li { display: flex; align-items: baseline; gap: 8px; font-size: var(--fs-body); line-height: 1.45; }
  .items li :global(.icon) { color: var(--ok); flex: none; }
  .chk { font-size: var(--fs-micro); font-weight: 600; color: var(--text-2); padding: 1px 7px; border-radius: var(--r-pill); background: var(--surface-2); flex: none; }
  .chk.done { background: var(--accent-soft); color: var(--accent-text); }
  .due { font-size: var(--fs-meta); color: var(--text-3); flex: none; }
  li.late .due { color: var(--warn); font-weight: 600; }
  li.late .due :global(.icon) { color: var(--warn); margin-right: 3px; }
</style>
