<script lang="ts">
  // Actions on the rows checked in a list (meetings, projects), shown while some are: "select
  // all" for the rows shown, how many are checked, Share (one archive of Sténo files), Delete, and
  // clearing (Escape too).
  import Icon from './Icon.svelte';
  import { t } from '../i18n.svelte';

  let {
    count,
    total,
    label,
    onall,
    onclear,
    onshare,
    ondelete,
  }: {
    /** Rows checked. */
    count: number;
    /** Rows shown. */
    total: number;
    /** How many are checked, in words ("2 réunions sélectionnées"). */
    label: string;
    onall: (on: boolean) => void;
    onclear: () => void;
    onshare: () => void;
    ondelete: () => void;
  } = $props();

  let box: HTMLInputElement | undefined = $state();
  $effect(() => {
    if (box) box.indeterminate = count > 0 && count < total;
  });
</script>

<div class="selbar" role="toolbar" aria-label={t('Actions sur la sélection')}>
  <input
    bind:this={box}
    type="checkbox"
    checked={total > 0 && count >= total}
    onchange={(e) => onall(e.currentTarget.checked)}
    aria-label={t('Tout sélectionner')}
    title={t('Tout sélectionner')}
  />
  <span class="count grow" aria-live="polite">{label}</span>
  <button class="btn sm" onclick={onshare} title={t('Un fichier Sténo par élément, réunis dans une archive .zip')}><Icon name="share" size={13} />{t('Partager…')}</button>
  <button class="btn sm danger" onclick={ondelete}><Icon name="trash" size={13} />{t('Supprimer…')}</button>
  <button class="btn ghost sm icon" onclick={onclear} title={t('Annuler la sélection (Échap)')} aria-label={t('Annuler la sélection')}><Icon name="x" size={13} /></button>
</div>

<style>
  .selbar {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 0 10px 8px;
    padding: 6px 6px 6px 12px;
    border-radius: 10px;
    background: var(--accent-soft);
    border: 1px solid var(--accent-line);
    animation: appear var(--t) var(--ease);
  }
  .count { margin-left: 4px; min-width: 0; font-size: var(--fs-meta); font-weight: 600; color: var(--accent-text); }
</style>
