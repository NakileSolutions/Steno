<script lang="ts">
  // Projet suggéré à partir de l'historique : l'utilisateur relit les réunions (toutes cochées),
  // corrige le nom, puis crée le projet ou rejoint le projet existant du même nom.
  import { api } from '../api';
  import { navigate } from '../router.svelte';
  import { loadProjects, projectName, projects } from '../projects.svelte';
  import { dayLabel } from '../format';
  import { toast, toastError } from '../ui.svelte';
  import type { ProjectSuggestion } from '../types';
  import { t, tn } from '../i18n.svelte';

  let { suggestion = $bindable(null), ondone }: { suggestion?: ProjectSuggestion | null; ondone?: () => void } = $props();
  let el: HTMLDialogElement | undefined = $state();
  let name = $state('');
  let checked = $state<Record<string, boolean>>({});
  let busy = $state(false);
  // Project created by an earlier attempt whose meetings could not be attached: a retry adds
  // them to it instead of creating a second project with the same name.
  let createdId = $state<number | null>(null);

  const projectId = $derived(suggestion?.project_id ?? createdId);
  const target = $derived(projectId ? projectName(projects.list, projectId) : null);
  const chosen = $derived(suggestion ? suggestion.meetings.filter((m) => checked[m.id]).map((m) => m.id) : []);

  $effect(() => {
    if (suggestion && el && !el.open) {
      name = suggestion.name;
      checked = Object.fromEntries(suggestion.meetings.map((m) => [m.id, true]));
      createdId = null;
      el.showModal();
    } else if (!suggestion && el?.open) el.close();
  });

  async function submit() {
    if (!suggestion || !chosen.length || (!target && !name.trim())) return;
    busy = true;
    try {
      let id = projectId;
      if (!id) {
        id = (await api.createProject(name.trim())).id;
        createdId = id;
      }
      const n = await api.setMeetingsProject(chosen, id);
      await loadProjects();
      toast(tn(n, '{n} réunion ajoutée au projet.', '{n} réunions ajoutées au projet.'));
      suggestion = null;
      ondone?.();
      navigate(`/projects/${id}`);
    } catch (e) {
      toastError(e);
      // The project may exist now: show it in the lists and offer to add the meetings to it.
      if (createdId) await loadProjects();
    } finally {
      busy = false;
    }
  }
</script>

<dialog bind:this={el} oncancel={(e) => { e.preventDefault(); suggestion = null; }} aria-labelledby="sugg-title">
  {#if suggestion}
    <form onsubmit={(e) => { e.preventDefault(); submit(); }}>
      <h2 id="sugg-title">{target ? t('Ajouter au projet « {name} »', { name: target }) : t('Créer un projet')}</h2>
      {#if !target}
        <label class="col">
          <span class="small muted">{t('Nom du projet')}</span>
          <!-- svelte-ignore a11y_autofocus (initial focus of a modal dialog, as the WAI-ARIA dialog pattern asks) -->
          <input class="input" bind:value={name} autofocus aria-label={t('Nom du projet')} />
        </label>
      {/if}
      <p class="small muted">{t('Réunions au même titre, sans projet. Décochez celles qui n’en font pas partie.')}</p>
      <ul class="mlist scroll">
        {#each suggestion.meetings as m (m.id)}
          <li>
            <label class="check">
              <input type="checkbox" bind:checked={checked[m.id]} />
              <span class="grow ellipsis">{m.title ?? t('Réunion sans titre')}</span>
              <span class="faint small">{dayLabel(m.started_at)}</span>
            </label>
          </li>
        {/each}
      </ul>
      <div class="row actions">
        <button type="button" class="btn" onclick={() => (suggestion = null)}>{t('Annuler')}</button>
        <button type="submit" class="btn primary" disabled={busy || !chosen.length || (!target && !name.trim())}>
          {target ? tn(chosen.length, 'Ajouter {n} réunion', 'Ajouter {n} réunions') : tn(chosen.length, 'Créer avec {n} réunion', 'Créer avec {n} réunions')}
        </button>
      </div>
    </form>
  {/if}
</dialog>

<style>
  dialog { width: min(520px, calc(100vw - 32px)); border: 0; border-radius: var(--radius-lg); padding: 0; background: var(--surface); color: var(--text); box-shadow: var(--shadow-lg); }
  dialog::backdrop { background: rgba(15, 17, 23, 0.38); }
  form { display: flex; flex-direction: column; gap: 12px; padding: 20px; }
  h2 { font-size: var(--fs-h3, 16px); }
  .col { display: flex; flex-direction: column; gap: 4px; }
  .mlist { list-style: none; margin: 0; padding: 4px 0; max-height: 320px; border: 1px solid var(--line); border-radius: 10px; }
  .mlist li { padding: 6px 10px; border-top: 1px solid var(--line); }
  .mlist li:first-child { border-top: 0; }
  .check { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .actions { justify-content: flex-end; gap: 8px; }
</style>
