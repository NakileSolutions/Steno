<script lang="ts">
  // "Share as a Sténo file", for a meeting, a whole project, or several meetings or projects checked
  // in their list (one Sténo file each, all in one `.zip`): the sender chooses whether the
  // transcript goes in. The summary, decisions, actions and their links always do; never the audio,
  // the asides or the notes. For a project, its template goes too, and the meetings left out
  // (confidential, being listened to) are named before anything is written; for a selection, so are
  // the items left out (confidential, planned, live, not found).
  // An extract (issue #947) becomes a `.steno` file of its own: a short meeting holding only its
  // sentences (never an aside), without summary, decisions, actions or notes.
  // Optionally, a password protects the file (each file of an archive): typed twice, 8 characters
  // at least, sent to the core only when the box is ticked, and never kept once the window is closed.
  import { api, isTauri } from '../api';
  import {
    MIN_PASSWORD_CHARS, passwordProblem, saveMeetingFile, saveProjectFile, saveSelectionArchive, stenoFiles,
  } from '../stenoFiles.svelte';
  import { fullDate } from '../format';
  import { extractLabel, saveExtractFile } from '../extracts';
  import type { LeftOutMeeting, ProjectFilePreview, SelectionLeftOut, SelectionShare } from '../types';
  import { toast, toastError } from '../ui.svelte';
  import { t, tn } from '../i18n.svelte';

  let el: HTMLDialogElement | undefined = $state();
  let transcript = $state(false);
  let protect = $state(false);
  let password = $state('');
  let confirmation = $state('');
  // The problem with the password is shown once the confirmation was left, or a save was tried.
  let checked = $state(false);
  let busy = $state(false);
  // A project: what its file would hold, asked when the window opens (`null` until the core answers).
  let plan = $state<ProjectFilePreview | null>(null);
  // A selection: what its archive would hold (`null` until the core answers).
  let selPlan = $state<SelectionShare | null>(null);
  let planError = $state<string | null>(null);
  const m = $derived(stenoFiles.share);
  const p = $derived(m ? null : stenoFiles.shareProject);
  const sel = $derived(m || p ? null : stenoFiles.shareSelection);
  const ex = $derived(m || p || sel ? null : stenoFiles.shareExtract);
  const projectsSel = $derived(!!sel && 'projectIds' in sel.selection);
  const selCount = $derived(sel ? ('meetingIds' in sel.selection ? sel.selection.meetingIds.length : sel.selection.projectIds.length) : 0);
  const open = $derived(!!(m || p || sel || ex));
  const problem = $derived(protect ? passwordProblem(password, confirmation) : null);
  // The window can write once what is left out is known (a project, a selection), and something can be shared.
  const ready = $derived(p ? !!plan : sel ? !!selPlan && selPlan.files > 0 : true);

  $effect(() => {
    if (open && el && !el.open) {
      transcript = false;
      protect = false;
      password = '';
      confirmation = '';
      checked = false;
      plan = null;
      selPlan = null;
      planError = null;
      if (p) void loadPlan(p.id);
      else if (sel) void loadSelectionPlan(sel);
      el.showModal();
    } else if (!open && el?.open) el.close();
  });

  async function loadPlan(id: number) {
    try {
      const got = await api.previewProjectFile(id);
      if (stenoFiles.shareProject?.id === id) plan = got;
    } catch (e) {
      planError = e instanceof Error ? e.message : String(e);
    }
  }

  async function loadSelectionPlan(request: NonNullable<typeof sel>) {
    try {
      const got = await api.previewShareSelection(request.selection);
      if (stenoFiles.shareSelection === request) selPlan = got;
    } catch (e) {
      if (stenoFiles.shareSelection === request) planError = e instanceof Error ? e.message : String(e);
    }
  }

  function close() {
    stenoFiles.share = null;
    stenoFiles.shareProject = null;
    stenoFiles.shareSelection = null;
    stenoFiles.shareExtract = null;
    password = '';
    confirmation = '';
  }

  /** A selected item, by its title or the name it had in the list. */
  function itemName(l: SelectionLeftOut): string {
    return l.title ?? sel?.names[String(l.id)] ?? (projectsSel ? String(l.id) : t('Réunion sans titre'));
  }

  function itemReason(l: SelectionLeftOut): string {
    switch (l.reason) {
      case 'confidential':
        return projectsSel ? t('confidentiel') : t('confidentielle');
      case 'planned':
        return t('prévue, pas encore eu lieu');
      case 'live':
        return t('en cours d’écoute');
      default:
        return projectsSel ? t('introuvable, peut-être déjà supprimé') : t('introuvable, peut-être déjà supprimée');
    }
  }

  const meetingReason = (l: LeftOutMeeting) => (l.reason === 'confidential' ? t('confidentielle') : t('en cours d’écoute'));

  async function submit() {
    if (!open || busy) return;
    if (problem) {
      checked = true;
      return;
    }
    // A project's file, or a selection's archive, is written only once what it leaves out was shown.
    if (!ready) return;
    busy = true;
    try {
      const pw = protect ? password : undefined;
      if (sel) {
        const before = selPlan;
        const saved = await saveSelectionArchive(sel.selection, transcript, pw);
        const names = sel.names;
        close();
        if (!saved) return;
        toast(t('Archive enregistrée : {file}', { file: saved.where.split(/[\\/]/).pop() ?? '' }));
        // Left out while the archive was written (made confidential, started…): named too.
        const late = saved.share.left_out.filter((l) => !before?.left_out.some((b) => b.id === l.id));
        if (late.length) {
          const list = late.map((l) => l.title ?? names[String(l.id)] ?? String(l.id)).join(', ');
          toast(tn(late.length, 'Laissé de côté pendant l’écriture : {names}', 'Laissés de côté pendant l’écriture : {names}', { names: list }), 'err');
        }
        return;
      }
      const where = m ? await saveMeetingFile(m, transcript, pw) : p ? await saveProjectFile(p, transcript, pw) : ex ? await saveExtractFile(ex, pw) : null;
      close();
      if (where) toast(t('Fichier Sténo enregistré : {file}', { file: where.split(/[\\/]/).pop() ?? '' }));
    } catch (e) {
      toastError(e);
    } finally {
      busy = false;
    }
  }
</script>

<dialog bind:this={el} oncancel={(e) => { e.preventDefault(); close(); }} aria-labelledby="share-title">
  {#if open}
    <form novalidate onsubmit={(e) => { e.preventDefault(); submit(); }}>
      {#if sel}
        <h2 id="share-title">{projectsSel ? tn(selCount, 'Partager {n} projet', 'Partager {n} projets') : tn(selCount, 'Partager {n} réunion', 'Partager {n} réunions')}</h2>
        <p class="small muted">
          {projectsSel
            ? t('Chaque projet devient un fichier Sténo, avec son modèle et ses réunions, et tous vont dans une archive .zip. Jamais l’audio, les apartés ni vos notes. La personne qui la reçoit l’ouvre dans Sténo.')
            : t('Chaque réunion devient un fichier Sténo (compte rendu, décisions, actions et leurs liens), et tous vont dans une archive .zip. Jamais l’audio, les apartés ni vos notes. La personne qui la reçoit l’ouvre dans Sténo.')}
        </p>
        {#if planError}
          <p class="err small" role="alert">{planError}</p>
        {:else if !selPlan}
          <p class="faint small">{t('Vérification de la sélection…')}</p>
        {:else}
          <p class="small">
            {#if selPlan.files}{tn(selPlan.files, '{n} fichier dans l’archive', '{n} fichiers dans l’archive')}{:else}{t('Rien à partager : aucun des éléments sélectionnés ne peut être partagé.')}{/if}
          </p>
          {#if selPlan.left_out.length}
            <div class="left-out" role="note" aria-label={t('Éléments laissés de côté')}>
              <p class="small">{tn(selPlan.left_out.length, '{n} élément laissé de côté :', '{n} éléments laissés de côté :')}</p>
              <ul class="small">
                {#each selPlan.left_out as l (l.id)}
                  <li><span class="ltitle">{itemName(l)}</span><span class="faint">{' — '}{itemReason(l)}</span></li>
                {/each}
              </ul>
            </div>
          {/if}
          {#if selPlan.meetings_left_out.length}
            <div class="left-out" role="note" aria-label={t('Réunions laissées de côté')}>
              <p class="small">{tn(selPlan.meetings_left_out.length, '{n} réunion de ces projets laissée de côté :', '{n} réunions de ces projets laissées de côté :')}</p>
              <ul class="small">
                {#each selPlan.meetings_left_out as l (l.meeting_id)}
                  <li>
                    <span class="ltitle">{l.title || t('Réunion sans titre')}</span>
                    <span class="faint">{' — '}{fullDate(l.started_at)}{' · '}{meetingReason(l)}</span>
                  </li>
                {/each}
              </ul>
            </div>
          {/if}
        {/if}
      {:else if p}
        <h2 id="share-title">{t('Partager le projet en fichier Sténo')}</h2>
        <p class="small muted">{t('Le fichier contient le modèle du projet (contexte, format, langue, réglages ; ni dépôts, ni connecteurs, ni documents) et ses réunions : comptes rendus, décisions, actions et leurs liens. Jamais l’audio, les apartés ni vos notes. La personne qui le reçoit l’ouvre dans Sténo.')}</p>
        {#if planError}
          <p class="err small" role="alert">{planError}</p>
        {:else if !plan}
          <p class="faint small">{t('Chargement…')}</p>
        {:else}
          <p class="small">
            {#if plan.meetings}{tn(plan.meetings, '{n} réunion dans le fichier', '{n} réunions dans le fichier')}{:else}{t('Aucune réunion à partager : le fichier ne contiendra que le modèle du projet.')}{/if}
          </p>
          {#if plan.left_out.length}
            <div class="left-out" role="note" aria-label={t('Réunions laissées de côté')}>
              <p class="small">{tn(plan.left_out.length, '{n} réunion laissée de côté :', '{n} réunions laissées de côté :')}</p>
              <ul class="small">
                {#each plan.left_out as l (l.meeting_id)}
                  <li>
                    <span class="ltitle">{l.title || t('Réunion sans titre')}</span>
                    <span class="faint">{' — '}{fullDate(l.started_at)}{' · '}{meetingReason(l)}</span>
                  </li>
                {/each}
              </ul>
            </div>
          {/if}
        {/if}
      {:else if ex}
        <h2 id="share-title">{t('Partager l’extrait en fichier Sténo')}</h2>
        <p class="small"><strong>{extractLabel(ex)}</strong></p>
        <p class="small muted">{t('Le fichier contient seulement les phrases de l’extrait, sans les apartés : ni compte rendu, ni décisions, ni actions, ni notes, ni audio. La personne qui le reçoit l’ouvre dans Sténo comme une courte réunion.')}</p>
      {:else}
        <h2 id="share-title">{t('Partager en fichier Sténo')}</h2>
        <p class="small muted">{t('Le fichier contient le compte rendu, les décisions, les actions et leurs liens. Jamais l’audio, les apartés ni vos notes. La personne qui le reçoit l’ouvre dans Sténo.')}</p>
      {/if}
      {#if !ex}
        <label class="check">
          <input type="checkbox" bind:checked={transcript} />
          <span>{p || sel ? t('Inclure les transcriptions') : t('Inclure la transcription')}<span class="faint small">{' — '}{t('sans les apartés')}</span></span>
        </label>
      {/if}
      <label class="check">
        <input type="checkbox" bind:checked={protect} />
        <span>{t('Protéger par un mot de passe')}</span>
      </label>
      {#if protect}
        <div class="password">
          <label class="col">
            <span class="small muted">{t('Mot de passe')}</span>
            <input class="input" type="password" autocomplete="new-password" minlength={MIN_PASSWORD_CHARS} bind:value={password} aria-describedby="share-password-note" />
          </label>
          <label class="col">
            <span class="small muted">{t('Confirmer le mot de passe')}</span>
            <input class="input" type="password" autocomplete="new-password" minlength={MIN_PASSWORD_CHARS} bind:value={confirmation} onblur={() => (checked = true)} />
          </label>
          {#if checked && problem}<p class="err small" role="alert">{problem}</p>{/if}
          <p id="share-password-note" class="faint small">
            {t('Au moins 8 caractères. Le mot de passe ne peut pas être récupéré : sans lui, le fichier ne s’ouvre pas. Transmettez-le au destinataire par un autre moyen que le fichier.')}
            {#if sel}{' '}{t('Il protège chaque fichier de l’archive.')}{/if}
          </p>
        </div>
      {/if}
      <div class="row actions">
        <button type="button" class="btn" onclick={close}>{t('Annuler')}</button>
        <button type="submit" class="btn primary" disabled={busy || !ready}>{isTauri ? t('Enregistrer…') : t('Télécharger')}</button>
      </div>
    </form>
  {/if}
</dialog>

<style>
  dialog { width: min(440px, calc(100vw - 32px)); padding: 22px 22px 18px; border: 1px solid var(--line); border-radius: 16px; background: var(--surface); color: var(--text); box-shadow: var(--shadow); }
  dialog::backdrop { background: rgba(15, 17, 23, 0.38); }
  form { display: flex; flex-direction: column; gap: 12px; }
  h2 { font-size: var(--fs-h3); }
  p { line-height: 1.55; }
  .check { display: flex; align-items: center; gap: 8px; cursor: pointer; }
  .password { display: flex; flex-direction: column; gap: 10px; padding-left: 24px; }
  .col { display: flex; flex-direction: column; gap: 4px; }
  .left-out { padding: 10px 12px; border: 1px solid var(--line); border-radius: 12px; background: var(--surface-2); }
  .left-out ul { margin: 6px 0 0; padding-left: 18px; display: flex; flex-direction: column; gap: 3px; max-height: 160px; overflow-y: auto; }
  .ltitle { overflow-wrap: anywhere; }
  .err { color: var(--err); }
  .actions { justify-content: flex-end; gap: 8px; margin-top: 6px; }
</style>
