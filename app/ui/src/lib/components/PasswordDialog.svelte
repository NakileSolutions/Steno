<script lang="ts">
  // Password window of a protected `.steno` file (picked, or received from the OS): the password
  // the sender gave by another way. The core's refusal of a wrong one (it cannot tell it from a
  // damaged file) is shown here and the user may try again; "Cancel" leaves the file unopened.
  // The password is never kept: the field is emptied whenever the window opens or closes.
  import { cancelPassword, stenoFiles, submitPassword } from '../stenoFiles.svelte';
  import { t } from '../i18n.svelte';

  let el: HTMLDialogElement | undefined = $state();
  let password = $state('');
  let busy = $state(false);
  const locked = $derived(stenoFiles.locked);

  $effect(() => {
    if (locked && el && !el.open) {
      password = '';
      busy = false;
      el.showModal();
    } else if (!locked && el?.open) {
      password = '';
      el.close();
    }
  });

  async function submit() {
    if (!password || busy) return;
    busy = true;
    try {
      await submitPassword(password);
    } finally {
      busy = false;
    }
  }
</script>

<dialog bind:this={el} oncancel={(e) => { e.preventDefault(); cancelPassword(); }} aria-labelledby="password-title">
  {#if locked}
    <form novalidate onsubmit={(e) => { e.preventDefault(); submit(); }}>
      <h2 id="password-title">{t('Fichier protégé par un mot de passe')}</h2>
      <p class="small muted">{t('Saisissez le mot de passe que l’expéditeur vous a communiqué.')}</p>
      <!-- svelte-ignore a11y_autofocus (initial focus of a modal dialog, as the WAI-ARIA dialog pattern asks) -->
      <input class="input" type="password" autocomplete="off" bind:value={password} aria-label={t('Mot de passe du fichier')} autofocus />
      {#if locked.error}<p class="err small" role="alert">{locked.error}</p>{/if}
      <div class="row actions">
        <button type="button" class="btn" onclick={cancelPassword}>{t('Annuler')}</button>
        <button type="submit" class="btn primary" disabled={busy || !password}>{t('Ouvrir')}</button>
      </div>
    </form>
  {/if}
</dialog>

<style>
  dialog { width: min(420px, calc(100vw - 32px)); padding: 22px 22px 18px; border: 1px solid var(--line); border-radius: 16px; background: var(--surface); color: var(--text); box-shadow: var(--shadow); }
  dialog::backdrop { background: rgba(15, 17, 23, 0.38); }
  form { display: flex; flex-direction: column; gap: 12px; }
  h2 { font-size: var(--fs-h3); }
  p { line-height: 1.55; }
  .err { color: var(--err); }
  .actions { justify-content: flex-end; gap: 8px; margin-top: 6px; }
</style>
