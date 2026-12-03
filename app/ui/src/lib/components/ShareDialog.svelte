<script lang="ts">
  // "Share as a Sténo file": the sender chooses whether the transcript goes in. The summary,
  // decisions, actions and their links always do; never the audio, the asides or the notes.
  import { isTauri } from '../api';
  import { saveMeetingFile, stenoFiles } from '../stenoFiles.svelte';
  import { toast, toastError } from '../ui.svelte';
  import { t } from '../i18n.svelte';

  let el: HTMLDialogElement | undefined = $state();
  let transcript = $state(false);
  let busy = $state(false);
  const m = $derived(stenoFiles.share);

  $effect(() => {
    if (m && el && !el.open) {
      transcript = false;
      el.showModal();
    } else if (!m && el?.open) el.close();
  });

  function close() {
    stenoFiles.share = null;
  }

  async function submit() {
    if (!m || busy) return;
    busy = true;
    try {
      const where = await saveMeetingFile(m, transcript);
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
    <form onsubmit={(e) => { e.preventDefault(); submit(); }}>
      <h2 id="share-title">{t('Partager en fichier Sténo')}</h2>
      <p class="small muted">{t('Le fichier contient le compte rendu, les décisions, les actions et leurs liens. Jamais l’audio, les apartés ni vos notes. La personne qui le reçoit l’ouvre dans Sténo.')}</p>
      <label class="check">
        <input type="checkbox" bind:checked={transcript} />
        <span>{t('Inclure la transcription')}<span class="faint small">{' — '}{t('sans les apartés')}</span></span>
      </label>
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
  .actions { justify-content: flex-end; gap: 8px; margin-top: 6px; }
</style>
