<script lang="ts">
  // "Share as a Sténo file", for a meeting or a whole project: the sender chooses whether the
  // transcript goes in. The summary, decisions, actions and their links always do; never the
  // audio, the asides or the notes. For a project, its template goes too, and the meetings left
  // out (confidential, being listened to) are named before anything is written.
  // Optionally, a password protects the file (typed twice, 8 characters at least): it is sent to
  // the core only when the box is ticked, and never kept once the window is closed.
  import { api, isTauri } from '../api';
  import { MIN_PASSWORD_CHARS, passwordProblem, saveMeetingFile, saveProjectFile, stenoFiles } from '../stenoFiles.svelte';
  import { fullDate } from '../format';
  import type { ProjectFilePreview } from '../types';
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
  let planError = $state<string | null>(null);
  const m = $derived(stenoFiles.share);
  const p = $derived(m ? null : stenoFiles.shareProject);
  const problem = $derived(protect ? passwordProblem(password, confirmation) : null);

  $effect(() => {
    if ((m || p) && el && !el.open) {
      transcript = false;
      protect = false;
      password = '';
      confirmation = '';
      checked = false;
      plan = null;
      planError = null;
      if (p) void loadPlan(p.id);
      el.showModal();
    } else if (!m && !p && el?.open) el.close();
  });

  async function loadPlan(id: number) {
    try {
      const got = await api.previewProjectFile(id);
      if (stenoFiles.shareProject?.id === id) plan = got;
    } catch (e) {
      planError = e instanceof Error ? e.message : String(e);
    }
  }

  function close() {
    stenoFiles.share = null;
    stenoFiles.shareProject = null;
    password = '';
    confirmation = '';
  }

  async function submit() {
    if ((!m && !p) || busy) return;
    if (problem) {
      checked = true;
      return;
    }
    // A project's file is written only once the meetings it leaves out were shown.
    if (p && !plan) return;
    busy = true;
    try {
      const pw = protect ? password : undefined;
      const where = m ? await saveMeetingFile(m, transcript, pw) : p ? await saveProjectFile(p, transcript, pw) : null;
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
  {#if m || p}
    <form novalidate onsubmit={(e) => { e.preventDefault(); submit(); }}>
      {#if p}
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
                    <span class="faint">{' — '}{fullDate(l.started_at)}{' · '}{l.reason === 'confidential' ? t('confidentielle') : t('en cours d’écoute')}</span>
                  </li>
                {/each}
              </ul>
            </div>
          {/if}
        {/if}
      {:else}
        <h2 id="share-title">{t('Partager en fichier Sténo')}</h2>
        <p class="small muted">{t('Le fichier contient le compte rendu, les décisions, les actions et leurs liens. Jamais l’audio, les apartés ni vos notes. La personne qui le reçoit l’ouvre dans Sténo.')}</p>
      {/if}
      <label class="check">
        <input type="checkbox" bind:checked={transcript} />
        <span>{p ? t('Inclure les transcriptions') : t('Inclure la transcription')}<span class="faint small">{' — '}{t('sans les apartés')}</span></span>
      </label>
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
          <p id="share-password-note" class="faint small">{t('Au moins 8 caractères. Le mot de passe ne peut pas être récupéré : sans lui, le fichier ne s’ouvre pas. Transmettez-le au destinataire par un autre moyen que le fichier.')}</p>
        </div>
      {/if}
      <div class="row actions">
        <button type="button" class="btn" onclick={close}>{t('Annuler')}</button>
        <button type="submit" class="btn primary" disabled={busy || (!!p && !plan)}>{isTauri ? t('Enregistrer…') : t('Télécharger')}</button>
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
  .left-out ul { margin: 6px 0 0; padding-left: 18px; display: flex; flex-direction: column; gap: 3px; }
  .ltitle { overflow-wrap: anywhere; }
  .err { color: var(--err); }
  .actions { justify-content: flex-end; gap: 8px; margin-top: 6px; }
</style>
