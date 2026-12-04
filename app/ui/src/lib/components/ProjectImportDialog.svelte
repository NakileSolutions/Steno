<script lang="ts">
  // Confirmation window of a `.steno` project file: the project, who sent it, its meetings (those
  // already here marked), whether the transcripts are in it; then where the meetings go: a new
  // project made of its template (the default), or an existing project (preselected when a file of
  // the same project already went into one), confidential or not, and whether newer exports update
  // the meetings imported before. A meeting already here is never duplicated. Nothing is written
  // before "Import".
  import { api } from '../api';
  import { navigate } from '../router.svelte';
  import { closeImport, stenoFiles } from '../stenoFiles.svelte';
  import { loadProjects, pickable, projects } from '../projects.svelte';
  import { fullDate, time } from '../format';
  import type { ImportOutcome } from '../types';
  import { toast } from '../ui.svelte';
  import { t, tn } from '../i18n.svelte';

  let el: HTMLDialogElement | undefined = $state();
  let target = $state<'new' | 'existing'>('new');
  let project = $state('');
  let confidential = $state(false);
  let update = $state(false);
  let busy = $state(false);
  let error = $state<string | null>(null);

  const file = $derived(stenoFiles.pendingProject);
  const preview = $derived(file?.preview ?? null);
  const shared = $derived(preview?.project ?? null);
  // The project a file of this project already went into, when meetings can still join it.
  const known = $derived(shared?.existing && !shared.existing.archived ? shared.existing : null);
  const here = $derived(preview ? preview.meetings.filter((m) => m.existing).length : 0);
  const newer = $derived(preview ? preview.meetings.filter((m) => m.existing?.newer) : []);
  const earlier = $derived([...new Set(newer.map((m) => m.existing?.from).filter((f): f is string => !!f))]);
  const choices = $derived(pickable(projects.list));

  $effect(() => {
    if (file && el && !el.open) {
      target = known ? 'existing' : 'new';
      project = known ? String(known.project_id) : '';
      confidential = false;
      update = false;
      error = null;
      void loadProjects();
      el.showModal();
    } else if (!file && el?.open) el.close();
  });

  /** What the import did, said in one line. */
  function summary(created: boolean, meetings: ImportOutcome[]): string {
    const count = (status: ImportOutcome['status']) => meetings.filter((m) => m.status === status).length;
    const parts = [
      count('created') ? tn(count('created'), '{n} réunion importée', '{n} réunions importées') : '',
      count('existing') ? tn(count('existing'), '{n} déjà présente', '{n} déjà présentes') : '',
      count('updated') ? tn(count('updated'), '{n} mise à jour', '{n} mises à jour') : '',
    ].filter(Boolean);
    if (!parts.length) return created ? t('Projet importé.') : t('Rien à importer : ces réunions sont déjà là.');
    const details = parts.join(', ');
    return created ? t('Projet importé : {details}.', { details }) : t('Réunions ajoutées au projet : {details}.', { details });
  }

  async function submit() {
    if (!file || busy) return;
    if (target === 'existing' && !project) {
      error = t('Choisissez le projet où ajouter les réunions.');
      return;
    }
    busy = true;
    error = null;
    try {
      const out = await api.importProjectFile(file.data, {
        projectId: target === 'existing' ? Number(project) : null,
        confidential,
        update,
        // The password the file was opened with, if it is protected.
        ...(file.password ? { password: file.password } : {}),
      });
      closeImport();
      void loadProjects();
      navigate(`/projects/${out.project_id}`);
      toast(summary(out.project_created, out.meetings));
    } catch (e) {
      // The core's message, already in the interface language.
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }
</script>

<dialog bind:this={el} oncancel={(e) => { e.preventDefault(); closeImport(); }} aria-labelledby="project-import-title">
  {#if file && preview && shared}
    <form onsubmit={(e) => { e.preventDefault(); submit(); }}>
      <h2 id="project-import-title">{t('Importer un projet')}</h2>
      <div class="card">
        <p class="ptitle">{shared.name}</p>
        <p class="small sender">
          {#if preview.sender}{t('Envoyé par {sender}', { sender: preview.sender })}{:else}{t('Expéditeur non indiqué')}{/if}
        </p>
        {#if preview.sender}<p class="faint small">{t('Nom saisi par l’expéditeur, non vérifié.')}</p>{/if}
        <ul class="facts small">
          <li>{tn(preview.meetings.length, '{n} réunion', '{n} réunions')}</li>
          {#if here}<li>{tn(here, '{n} déjà présente', '{n} déjà présentes')}</li>{/if}
          <li>{preview.transcript ? t('Transcriptions incluses') : t('Sans transcription')}</li>
        </ul>
        {#if preview.meetings.length}
          <ul class="meetings small" aria-label={t('Réunions du fichier')}>
            {#each preview.meetings as m (m.share_id)}
              <li>
                <span class="mtitle">{m.title || t('Réunion sans titre')}</span>
                <span class="faint tnum">{' — '}{fullDate(m.started_at)}</span>
                {#if m.existing}<span class="tag">{m.existing.newer ? t('version plus récente') : t('déjà présente')}</span>{/if}
              </li>
            {/each}
          </ul>
        {/if}
        <p class="faint small tnum">{t('Fichier écrit le {date} à {time}', { date: fullDate(preview.exported_at), time: time(preview.exported_at) })}</p>
      </div>
      <fieldset class="col">
        <legend class="small muted">{t('Où mettre les réunions')}</legend>
        <label class="check">
          <input type="radio" name="project-target" value="new" bind:group={target} />
          <span>{t('Créer un nouveau projet')}<span class="faint small">{' — '}{t('avec son contexte et son format')}</span></span>
        </label>
        <label class="check">
          <input type="radio" name="project-target" value="existing" bind:group={target} />
          <span>{t('Ajouter les réunions à un projet existant')}</span>
        </label>
        {#if target === 'existing'}
          <select class="input" bind:value={project} aria-label={t('Projet où ajouter les réunions')}>
            <option value="">{t('Choisir un projet…')}</option>
            {#if known && !choices.some((c) => c.id === known.project_id)}<option value={String(known.project_id)}>{known.name}</option>{/if}
            {#each choices as c (c.id)}<option value={String(c.id)}>{c.name}</option>{/each}
          </select>
          {#if known}<p class="faint small">{t('Un fichier de ce projet a déjà été importé dans « {name} ».', { name: known.name })}</p>{/if}
        {/if}
      </fieldset>
      <label class="check">
        <input type="checkbox" bind:checked={confidential} />
        <span>{t('Confidentiel')}<span class="faint small">{' — '}{t('aucun appel à une IA qui quitte l’ordinateur')}</span></span>
      </label>
      {#if newer.length}
        <label class="check">
          <input type="checkbox" bind:checked={update} />
          <span>{tn(newer.length, 'Mettre à jour la réunion déjà importée avec cette version plus récente', 'Mettre à jour les {n} réunions déjà importées avec cette version plus récente')}</span>
        </label>
        <p class="faint small">
          {#if earlier.length}{t('Import précédent : {sender}.', { sender: earlier.join(', ') })}{:else}{t('Import précédent : expéditeur non indiqué.')}{/if}
        </p>
      {/if}
      {#if error}<p class="err small" role="alert">{error}</p>{/if}
      <div class="row actions">
        <button type="button" class="btn" onclick={closeImport}>{t('Annuler')}</button>
        <button type="submit" class="btn primary" disabled={busy}>{t('Importer')}</button>
      </div>
    </form>
  {/if}
</dialog>

<style>
  dialog { width: min(480px, calc(100vw - 32px)); padding: 22px 22px 18px; border: 1px solid var(--line); border-radius: 16px; background: var(--surface); color: var(--text); box-shadow: var(--shadow); }
  dialog::backdrop { background: rgba(15, 17, 23, 0.38); }
  form { display: flex; flex-direction: column; gap: 12px; }
  h2 { font-size: var(--fs-h3); }
  .card { display: flex; flex-direction: column; gap: 3px; padding: 12px 14px; border: 1px solid var(--line); border-radius: 12px; background: var(--surface-2); }
  .ptitle { font-weight: 600; overflow-wrap: anywhere; }
  .sender { margin-top: 6px; overflow-wrap: anywhere; }
  .facts { display: flex; flex-wrap: wrap; gap: 4px 14px; margin: 6px 0 2px; padding: 0; list-style: none; color: var(--text-2); }
  .meetings { max-height: 160px; overflow-y: auto; margin: 4px 0; padding-left: 18px; display: flex; flex-direction: column; gap: 3px; }
  .mtitle { overflow-wrap: anywhere; }
  .tag { margin-left: 6px; padding: 0 6px; border-radius: 999px; background: var(--surface); border: 1px solid var(--line); color: var(--text-2); }
  fieldset { border: 0; margin: 0; padding: 0; }
  .col { display: flex; flex-direction: column; gap: 6px; }
  .check { display: flex; align-items: center; gap: 8px; cursor: pointer; }
  .err { color: var(--err); }
  .actions { justify-content: flex-end; gap: 8px; margin-top: 6px; }
</style>
