<script lang="ts">
  // Confirmation window of an archive of `.steno` files (a `.zip` received from someone): every file
  // it holds — each meeting with its date, each project with its meetings, those already here
  // marked, those that cannot be read with their reason — then where they go: the meetings into one
  // project for all (or none), each project into a new one or the one already imported from it;
  // confidential or not, and whether newer exports update the meetings imported before. Nothing is
  // written before "Import"; merging is offered for a file opened on its own, never for an archive.
  import { api } from '../api';
  import { navigate } from '../router.svelte';
  import { closeImport, stenoFiles } from '../stenoFiles.svelte';
  import { loadProjects, pickable, projects } from '../projects.svelte';
  import { fullDate } from '../format';
  import type { ArchiveFilePreview, ArchiveImportOutcome, ImportOutcome, SharePreview } from '../types';
  import { toast } from '../ui.svelte';
  import { t, tn } from '../i18n.svelte';

  let el: HTMLDialogElement | undefined = $state();
  let project = $state('');
  let confidential = $state(false);
  let update = $state(false);
  let busy = $state(false);
  let error = $state<string | null>(null);

  const file = $derived(stenoFiles.pendingArchive);
  const files = $derived(file?.preview.files ?? []);
  const readable = $derived(files.filter((f): f is ArchiveFilePreview & { preview: SharePreview } => !!f.preview));
  const meetingFiles = $derived(readable.filter((f) => f.preview.kind !== 'project'));
  const projectFiles = $derived(readable.filter((f) => f.preview.kind === 'project'));
  const unreadable = $derived(files.filter((f) => !f.preview).length);
  // Meetings (of meeting files and of project files) that are newer exports of meetings imported before.
  const newer = $derived(readable.flatMap((f) => f.preview.meetings).filter((m) => m.existing?.newer).length);
  const transcript = $derived(readable.some((f) => f.preview.transcript));
  const senders = $derived([...new Set(readable.map((f) => f.preview.sender).filter((s): s is string => !!s))]);

  $effect(() => {
    if (file && el && !el.open) {
      project = '';
      confidential = false;
      update = false;
      error = null;
      void loadProjects();
      el.showModal();
    } else if (!file && el?.open) el.close();
  });

  /** What the import did, in one line. */
  function summary(out: ArchiveImportOutcome): string {
    const meetings: ImportOutcome[] = out.files.flatMap((f) => (f.meeting ? [f.meeting] : (f.project?.meetings ?? [])));
    const count = (status: ImportOutcome['status']) => meetings.filter((m) => m.status === status).length;
    const created = out.files.filter((f) => f.project?.project_created).length;
    const parts = [
      created ? tn(created, '{n} projet créé', '{n} projets créés') : '',
      count('created') ? tn(count('created'), '{n} réunion importée', '{n} réunions importées') : '',
      count('existing') ? tn(count('existing'), '{n} déjà présente', '{n} déjà présentes') : '',
      count('updated') ? tn(count('updated'), '{n} mise à jour', '{n} mises à jour') : '',
    ].filter(Boolean);
    return parts.length ? t('Archive importée : {details}.', { details: parts.join(', ') }) : t('Rien à importer depuis cette archive.');
  }

  async function submit() {
    if (!file || busy || !readable.length) return;
    busy = true;
    error = null;
    try {
      const out = await api.importArchive(file.data, {
        projectId: project ? Number(project) : null,
        confidential,
        update,
        // The password the archive was opened with, if it holds protected files.
        ...(file.password ? { password: file.password } : {}),
      });
      const toProjects = !meetingFiles.length;
      closeImport();
      void loadProjects();
      navigate(toProjects ? '/projects' : '/meetings');
      toast(summary(out), 'ok');
      const failed = out.files.filter((f) => f.error);
      if (failed.length) {
        const names = failed.map((f) => `${f.name} (${f.error})`).join(', ');
        toast(tn(failed.length, 'Non importé : {names}', 'Non importés : {names}', { names }), 'err');
      }
    } catch (e) {
      // The core's message, already in the interface language.
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }
</script>

<dialog bind:this={el} oncancel={(e) => { e.preventDefault(); closeImport(); }} aria-labelledby="archive-import-title">
  {#if file}
    <form onsubmit={(e) => { e.preventDefault(); submit(); }}>
      <h2 id="archive-import-title">{t('Importer une archive')}</h2>
      <div class="card">
        <ul class="facts small">
          <li>{tn(files.length, '{n} fichier Sténo', '{n} fichiers Sténo')}</li>
          {#if unreadable}<li class="err">{tn(unreadable, '{n} illisible', '{n} illisibles')}</li>{/if}
          <li>{transcript ? t('Transcriptions incluses') : t('Sans transcription')}</li>
        </ul>
        <p class="small sender">
          {#if senders.length}{t('Envoyée par {sender}', { sender: senders.join(', ') })}{:else}{t('Expéditeur non indiqué')}{/if}
        </p>
        {#if senders.length}<p class="faint small">{t('Nom saisi par l’expéditeur, non vérifié.')}</p>{/if}
        <ul class="files small" aria-label={t('Fichiers de l’archive')}>
          {#each files as f, i (i)}
            <li>
              {#if f.preview?.kind === 'project' && f.preview.project}
                <span class="ftitle">{f.preview.project.name}</span>
                <span class="faint">{' — '}{t('projet')}{' · '}{tn(f.preview.meetings.length, '{n} réunion', '{n} réunions')}</span>
                {#if f.preview.project.existing}<span class="tag">{t('projet déjà importé')}</span>{/if}
              {:else if f.preview}
                {@const m = f.preview.meetings[0]}
                <span class="ftitle">{m?.title || t('Réunion sans titre')}</span>
                {#if m}<span class="faint tnum">{' — '}{fullDate(m.started_at)}</span>{/if}
                {#if m?.existing}<span class="tag">{m.existing.newer ? t('version plus récente') : t('déjà présente')}</span>{/if}
              {:else}
                <span class="ftitle">{f.name}</span>
                <span class="err">{' — '}{f.error}</span>
              {/if}
            </li>
          {/each}
        </ul>
      </div>
      {#if meetingFiles.length}
        <label class="col">
          <span class="small muted">{t('Projet des réunions')}</span>
          <select class="input" bind:value={project} aria-label={t('Projet des réunions importées')}>
            <option value="">{t('Sans projet')}</option>
            {#each pickable(projects.list) as p (p.id)}<option value={String(p.id)}>{p.name}</option>{/each}
          </select>
        </label>
      {/if}
      {#if projectFiles.length}
        <p class="faint small">{t('Chaque projet devient un nouveau projet, ou rejoint celui déjà importé d’un fichier du même projet.')}</p>
      {/if}
      <label class="check">
        <input type="checkbox" bind:checked={confidential} />
        <span>{t('Confidentiel')}<span class="faint small">{' — '}{t('aucun appel à une IA qui quitte l’ordinateur')}</span></span>
      </label>
      {#if newer}
        <label class="check">
          <input type="checkbox" bind:checked={update} />
          <span>{tn(newer, 'Mettre à jour la réunion déjà importée avec sa version plus récente', 'Mettre à jour les {n} réunions déjà importées avec leur version plus récente')}</span>
        </label>
      {/if}
      {#if error}<p class="err small" role="alert">{error}</p>{/if}
      <div class="row actions">
        <button type="button" class="btn" onclick={closeImport}>{t('Annuler')}</button>
        <button type="submit" class="btn primary" disabled={busy || !readable.length}>{t('Importer')}</button>
      </div>
    </form>
  {/if}
</dialog>

<style>
  dialog { width: min(500px, calc(100vw - 32px)); padding: 22px 22px 18px; border: 1px solid var(--line); border-radius: 16px; background: var(--surface); color: var(--text); box-shadow: var(--shadow); }
  dialog::backdrop { background: rgba(15, 17, 23, 0.38); }
  form { display: flex; flex-direction: column; gap: 12px; }
  h2 { font-size: var(--fs-h3); }
  .card { display: flex; flex-direction: column; gap: 3px; padding: 12px 14px; border: 1px solid var(--line); border-radius: 12px; background: var(--surface-2); }
  .sender { margin-top: 4px; overflow-wrap: anywhere; }
  .facts { display: flex; flex-wrap: wrap; gap: 4px 14px; margin: 0 0 2px; padding: 0; list-style: none; color: var(--text-2); }
  .files { max-height: 220px; overflow-y: auto; margin: 6px 0 2px; padding-left: 18px; display: flex; flex-direction: column; gap: 3px; }
  .ftitle { overflow-wrap: anywhere; }
  .tag { margin-left: 6px; padding: 0 6px; border-radius: 999px; background: var(--surface); border: 1px solid var(--line); color: var(--text-2); }
  .col { display: flex; flex-direction: column; gap: 6px; }
  .check { display: flex; align-items: center; gap: 8px; cursor: pointer; }
  .err { color: var(--err); }
  .actions { justify-content: flex-end; gap: 8px; margin-top: 6px; }
</style>
