<script lang="ts">
  // Confirmation window of a `.steno` file holding a new meeting: what the file holds, then where
  // the meeting goes (project, confidential). Nothing is written before "Import". Merging the file
  // into an existing meeting (a later step of issue #539) will add its choice next to the project.
  import { api } from '../api';
  import { navigate } from '../router.svelte';
  import { closeImport, stenoFiles } from '../stenoFiles.svelte';
  import { loadProjects, pickable, projects } from '../projects.svelte';
  import { fullDate, time } from '../format';
  import { toast } from '../ui.svelte';
  import { t, tn } from '../i18n.svelte';

  let el: HTMLDialogElement | undefined = $state();
  let project = $state('');
  let confidential = $state(false);
  let busy = $state(false);
  let error = $state<string | null>(null);

  const file = $derived(stenoFiles.pending);
  const preview = $derived(file?.preview ?? null);
  const meeting = $derived(preview?.meetings[0] ?? null);

  $effect(() => {
    if (file && el && !el.open) {
      project = '';
      confidential = false;
      error = null;
      void loadProjects();
      el.showModal();
    } else if (!file && el?.open) el.close();
  });

  async function submit() {
    if (!file || busy) return;
    busy = true;
    error = null;
    try {
      const out = await api.importMeetingFile(file.data, {
        projectId: project ? Number(project) : null,
        confidential,
        // The password the file was opened with, if it is protected.
        ...(file.password ? { password: file.password } : {}),
      });
      closeImport();
      navigate(`/meetings/${out.meeting_id}`);
      if (out.status === 'created') toast(t('Réunion importée.'));
    } catch (e) {
      // The core's message, already in the interface language.
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }
</script>

<dialog bind:this={el} oncancel={(e) => { e.preventDefault(); closeImport(); }} aria-labelledby="import-title">
  {#if file && preview && meeting}
    <form onsubmit={(e) => { e.preventDefault(); submit(); }}>
      <h2 id="import-title">{t('Importer une réunion')}</h2>
      <div class="card">
        <p class="mtitle">{meeting.title || t('Réunion sans titre')}</p>
        <p class="small muted tnum">{fullDate(meeting.started_at)} · {time(meeting.started_at)}{#if meeting.ended_at}{' – '}{time(meeting.ended_at)}{/if}</p>
        <p class="small sender">
          {#if preview.sender}{t('Envoyée par {sender}', { sender: preview.sender })}{:else}{t('Expéditeur non indiqué')}{/if}
        </p>
        {#if preview.sender}<p class="faint small">{t('Nom saisi par l’expéditeur, non vérifié.')}</p>{/if}
        <ul class="facts small">
          <li>{tn(meeting.segments, '{n} phrase', '{n} phrases')}</li>
          <li>{tn(meeting.decisions, '{n} décision', '{n} décisions')}</li>
          <li>{tn(meeting.actions, '{n} action', '{n} actions')}</li>
          <li>{tn(meeting.refs, '{n} lien', '{n} liens')}</li>
          <li>{preview.transcript ? t('Transcription incluse') : t('Sans transcription')}</li>
        </ul>
        <p class="faint small tnum">{t('Fichier écrit le {date} à {time}', { date: fullDate(preview.exported_at), time: time(preview.exported_at) })}</p>
      </div>
      <label class="col">
        <span class="small muted">{t('Projet')}</span>
        <select class="input" bind:value={project} aria-label={t('Projet de la réunion importée')}>
          <option value="">{t('Sans projet')}</option>
          {#each pickable(projects.list) as p (p.id)}<option value={String(p.id)}>{p.name}</option>{/each}
        </select>
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={confidential} />
        <span>{t('Confidentielle')}<span class="faint small">{' — '}{t('aucun appel à une IA qui quitte l’ordinateur')}</span></span>
      </label>
      {#if error}<p class="err small" role="alert">{error}</p>{/if}
      <div class="row actions">
        <button type="button" class="btn" onclick={closeImport}>{t('Annuler')}</button>
        <button type="submit" class="btn primary" disabled={busy}>{t('Importer')}</button>
      </div>
    </form>
  {/if}
</dialog>

<style>
  dialog { width: min(460px, calc(100vw - 32px)); padding: 22px 22px 18px; border: 1px solid var(--line); border-radius: 16px; background: var(--surface); color: var(--text); box-shadow: var(--shadow); }
  dialog::backdrop { background: rgba(15, 17, 23, 0.38); }
  form { display: flex; flex-direction: column; gap: 12px; }
  h2 { font-size: var(--fs-h3); }
  .card { display: flex; flex-direction: column; gap: 3px; padding: 12px 14px; border: 1px solid var(--line); border-radius: 12px; background: var(--surface-2); }
  .mtitle { font-weight: 600; overflow-wrap: anywhere; }
  .sender { margin-top: 6px; overflow-wrap: anywhere; }
  .facts { display: flex; flex-wrap: wrap; gap: 4px 14px; margin: 6px 0 2px; padding: 0; list-style: none; color: var(--text-2); }
  .col { display: flex; flex-direction: column; gap: 4px; }
  .check { display: flex; align-items: center; gap: 8px; cursor: pointer; }
  .err { color: var(--err); }
  .actions { justify-content: flex-end; gap: 8px; margin-top: 6px; }
</style>
