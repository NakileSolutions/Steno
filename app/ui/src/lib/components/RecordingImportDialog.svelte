<script lang="ts">
  // Import window of an audio or video recording: the file (or, outside the app, its path), then the
  // meeting it becomes (title from the file name and date from the file, both editable; project,
  // confidential, context), then the progress of the transcription, which can be cancelled. Nothing
  // is written before « Importer », and a cancelled or failed import leaves no meeting. Starting to
  // listen cancels the import (a live meeting cannot be redone, an import can): the window says so.
  import { api } from '../api';
  import { navigate } from '../router.svelte';
  import { closeRecordingImport, openRecordingPath, recordings } from '../recordingImport.svelte';
  import { loadProjects, pickable, projects } from '../projects.svelte';
  import { toast } from '../ui.svelte';
  import { t, tn } from '../i18n.svelte';

  let el: HTMLDialogElement | undefined = $state();
  let path = $state('');
  let title = $state('');
  let date = $state('');
  let hour = $state('');
  let project = $state('');
  let confidential = $state(false);
  let context = $state('');
  let busy = $state(false);
  let error = $state<string | null>(null);
  /** The import this window started (or picked up): its end is announced once. */
  let followed = $state<string | null>(null);

  const preview = $derived(recordings.preview);
  const current = $derived(recordings.current);
  const running = $derived(current?.state === 'running');
  /** The import was cancelled because listening started (not by the user). */
  const byListening = $derived(current?.state === 'cancelled' && current.cancelled_by === 'listening');
  /** Showing the progress (or the failure, or the cancellation by listening) of an import rather than the form. */
  const progressView = $derived(!!current && (running || (current.id === followed && (current.state === 'failed' || byListening))));

  const pad = (n: number) => String(n).padStart(2, '0');

  $effect(() => {
    if (recordings.open && el && !el.open) {
      error = null;
      if (running) followed = current?.id ?? null;
      el.showModal();
    } else if (!recordings.open && el?.open) el.close();
  });

  // A new file: its title and date fill the form.
  $effect(() => {
    const p = recordings.preview;
    if (!p) return;
    title = p.title;
    const d = p.started_at ? new Date(p.started_at) : new Date();
    date = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
    hour = `${pad(d.getHours())}:${pad(d.getMinutes())}`;
    project = '';
    confidential = false;
    context = '';
    error = null;
    void loadProjects();
  });

  // The end of the import this window follows.
  $effect(() => {
    const r = recordings.current;
    if (!r || r.id !== followed || r.state === 'running') return;
    if (r.state === 'done' && r.meeting_id) {
      followed = null;
      closeRecordingImport();
      navigate(`/meetings/${r.meeting_id}`);
      toast(t('Enregistrement importé.'));
    } else if (r.state === 'cancelled' && r.cancelled_by === 'listening') {
      // Shown in the window while it is open; otherwise said once, as a toast.
      if (!recordings.open) {
        followed = null;
        toast(t('Import annulé car l’écoute a démarré. Relancez-le après la réunion.'));
      }
    } else if (r.state === 'cancelled') {
      followed = null;
      closeRecordingImport();
      toast(t('Import annulé : aucune réunion créée.'));
    }
  });

  const STAGE: Record<string, () => string> = {
    starting: () => t('Préparation…'),
    decode: () => t('Lecture du fichier…'),
    transcribe: () => t('Transcription…'),
    diarize: () => t('Identification des voix…'),
    saving: () => t('Création de la réunion…'),
  };
  const percent = $derived(current && current.total > 0 ? Math.min(100, Math.round((current.done / current.total) * 100)) : null);

  function sizeLabel(bytes: number): string {
    if (bytes >= 1e9) return t('{n} Go', { n: (bytes / 1e9).toFixed(1) });
    if (bytes >= 1e6) return t('{n} Mo', { n: Math.round(bytes / 1e6) });
    return t('{n} Ko', { n: Math.max(1, Math.round(bytes / 1e3)) });
  }

  async function choosePath() {
    if (!path.trim()) return;
    await openRecordingPath(path.trim());
  }

  async function submit() {
    if (!preview || busy) return;
    busy = true;
    error = null;
    try {
      const at = date && hour ? new Date(`${date}T${hour}:00`) : null;
      const r = await api.importRecording(preview.path, {
        title: title.trim(),
        ...(at && !Number.isNaN(at.getTime()) ? { startedAt: at.toISOString() } : {}),
        projectId: project ? Number(project) : null,
        confidential,
        context: context.trim(),
      });
      followed = r.id;
      recordings.current = r;
    } catch (e) {
      // The core's message, already in the interface language.
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }

  async function cancel() {
    if (current && running) await api.cancelRecordingImport(current.id).catch(() => {});
  }

  /** Esc or « Fermer »: a running import goes on in the background (the window comes back with « Importer un enregistrement… »). */
  function close() {
    if (current && (current.state === 'failed' || current.state === 'cancelled') && current.id === followed) followed = null;
    closeRecordingImport();
  }
</script>

<dialog bind:this={el} oncancel={(e) => { e.preventDefault(); close(); }} aria-labelledby="recording-import-title">
  {#if recordings.open}
    <div class="body">
      <h2 id="recording-import-title">{t('Importer un enregistrement')}</h2>
      {#if progressView && current}
        <div class="card">
          <p class="mtitle">{current.title}</p>
          <p class="small muted name">{current.file_name}</p>
        </div>
        {#if byListening}
          <p class="small" role="status">{t('L’import a été annulé car l’écoute d’une réunion a démarré : une écoute en direct ne peut pas être refaite, un import si.')}</p>
          <p class="faint small">{t('Aucune réunion n’a été créée. Relancez l’import une fois l’écoute arrêtée.')}</p>
          <div class="row actions">
            <button type="button" class="btn primary" onclick={close}>{t('Fermer')}</button>
          </div>
        {:else if current.state === 'failed'}
          <p class="err small" role="alert">{current.error || t('La transcription du fichier a échoué.')}</p>
          <p class="faint small">{t('Aucune réunion n’a été créée.')}</p>
          <div class="row actions">
            <button type="button" class="btn primary" onclick={close}>{t('Fermer')}</button>
          </div>
        {:else}
          <div class="col" role="status" aria-live="polite">
            <p class="small">{(STAGE[current.stage] ?? STAGE.starting)()}{#if percent !== null}{' '}<span class="tnum">{percent} %</span>{/if}</p>
            <progress max="100" value={percent ?? undefined} aria-label={t('Avancement de l’import')}></progress>
            {#if current.sentences}<p class="faint small tnum">{tn(current.sentences, '{n} phrase reconnue', '{n} phrases reconnues')}</p>{/if}
          </div>
          <p class="faint small">{t('Tout se passe sur cet ordinateur. Vous pouvez fermer cette fenêtre : l’import continue.')}</p>
          <div class="row actions">
            <button type="button" class="btn" onclick={close}>{t('Fermer')}</button>
            <button type="button" class="btn danger" onclick={cancel}>{t('Annuler l’import')}</button>
          </div>
        {/if}
      {:else if !preview && recordings.askPath}
        <form class="col" onsubmit={(e) => { e.preventDefault(); void choosePath(); }}>
          <label class="col">
            <span class="small muted">{t('Chemin du fichier audio ou vidéo')}</span>
            <input class="input" bind:value={path} placeholder="/home/…/enregistrement.m4a" aria-label={t('Chemin du fichier audio ou vidéo')} />
          </label>
          <div class="row actions">
            <button type="button" class="btn" onclick={close}>{t('Annuler')}</button>
            <button type="submit" class="btn primary" disabled={!path.trim()}>{t('Continuer')}</button>
          </div>
        </form>
      {:else if preview}
        <form class="col" onsubmit={(e) => { e.preventDefault(); void submit(); }}>
          <div class="card">
            <p class="mtitle name">{preview.file_name}</p>
            <p class="small muted tnum">{sizeLabel(preview.size)}</p>
          </div>
          <label class="col">
            <span class="small muted">{t('Titre')}</span>
            <input class="input" bind:value={title} aria-label={t('Titre de la réunion importée')} />
          </label>
          <div class="row when">
            <label class="col grow"><span class="small muted">{t('Date')}</span><input class="input" type="date" bind:value={date} aria-label={t('Date de la réunion importée')} /></label>
            <label class="col"><span class="small muted">{t('Heure')}</span><input class="input" type="time" bind:value={hour} aria-label={t('Heure de la réunion importée')} /></label>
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
          <label class="col">
            <span class="small muted">{t('Contexte')}<span class="faint">{' — '}{t('facultatif')}</span></span>
            <textarea class="input" rows="3" bind:value={context} placeholder={t('De quoi parle la réunion, qui y participe…')} aria-label={t('Contexte de la réunion importée')}></textarea>
          </label>
          <p class="faint small">{t('Le fichier est transcrit sur cet ordinateur, voix séparées, dans la langue du projet (sinon celle des réglages). Il n’est ni copié ni modifié. Le compte rendu est rédigé quand vous le demandez.')}</p>
          {#if running}<p class="small" role="status">{t('Un autre enregistrement est en cours d’import.')}</p>{/if}
          {#if error}<p class="err small" role="alert">{error}</p>{/if}
          <div class="row actions">
            <button type="button" class="btn" onclick={close}>{t('Annuler')}</button>
            <button type="submit" class="btn primary" disabled={busy || running}>{t('Importer')}</button>
          </div>
        </form>
      {/if}
    </div>
  {/if}
</dialog>

<style>
  dialog { width: min(480px, calc(100vw - 32px)); padding: 22px 22px 18px; border: 1px solid var(--line); border-radius: 16px; background: var(--surface); color: var(--text); box-shadow: var(--shadow); }
  dialog::backdrop { background: rgba(15, 17, 23, 0.38); }
  .body, form { display: flex; flex-direction: column; gap: 12px; }
  h2 { font-size: var(--fs-h3); }
  .card { display: flex; flex-direction: column; gap: 3px; padding: 12px 14px; border: 1px solid var(--line); border-radius: 12px; background: var(--surface-2); }
  .mtitle { font-weight: 600; }
  .name { overflow-wrap: anywhere; }
  .col { display: flex; flex-direction: column; gap: 6px; }
  .when { gap: 10px; }
  .check { display: flex; align-items: center; gap: 8px; cursor: pointer; }
  textarea { resize: vertical; font: inherit; }
  progress { width: 100%; height: 8px; accent-color: var(--accent); }
  .err { color: var(--err); }
  .actions { justify-content: flex-end; gap: 8px; margin-top: 6px; }
</style>
