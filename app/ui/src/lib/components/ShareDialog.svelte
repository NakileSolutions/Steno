<script lang="ts">
  // "Share as a Sténo file": the sender chooses whether the transcript goes in. The summary,
  // decisions, actions and their links always do; never the audio, the asides or the notes.
  // Optionally, a password protects the file (typed twice, 8 characters at least): it is sent to
  // the core only when the box is ticked, and never kept once the window is closed.
  import { isTauri } from '../api';
  import { MIN_PASSWORD_CHARS, passwordProblem, saveMeetingFile, stenoFiles } from '../stenoFiles.svelte';
  import { toast, toastError } from '../ui.svelte';
  import { t } from '../i18n.svelte';

  let el: HTMLDialogElement | undefined = $state();
  let transcript = $state(false);
  let protect = $state(false);
  let password = $state('');
  let confirmation = $state('');
  // The problem with the password is shown once the confirmation was left, or a save was tried.
  let checked = $state(false);
  let busy = $state(false);
  const m = $derived(stenoFiles.share);
  const problem = $derived(protect ? passwordProblem(password, confirmation) : null);

  $effect(() => {
    if (m && el && !el.open) {
      transcript = false;
      protect = false;
      password = '';
      confirmation = '';
      checked = false;
      el.showModal();
    } else if (!m && el?.open) el.close();
  });

  function close() {
    stenoFiles.share = null;
    password = '';
    confirmation = '';
  }

  async function submit() {
    if (!m || busy) return;
    if (problem) {
      checked = true;
      return;
    }
    busy = true;
    try {
      const where = await saveMeetingFile(m, transcript, protect ? password : undefined);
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
  {#if m}
    <form novalidate onsubmit={(e) => { e.preventDefault(); submit(); }}>
      <h2 id="share-title">{t('Partager en fichier Sténo')}</h2>
      <p class="small muted">{t('Le fichier contient le compte rendu, les décisions, les actions et leurs liens. Jamais l’audio, les apartés ni vos notes. La personne qui le reçoit l’ouvre dans Sténo.')}</p>
      <label class="check">
        <input type="checkbox" bind:checked={transcript} />
        <span>{t('Inclure la transcription')}<span class="faint small">{' — '}{t('sans les apartés')}</span></span>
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
        <button type="submit" class="btn primary" disabled={busy}>{isTauri ? t('Enregistrer…') : t('Télécharger')}</button>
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
  .err { color: var(--err); }
  .actions { justify-content: flex-end; gap: 8px; margin-top: 6px; }
</style>
