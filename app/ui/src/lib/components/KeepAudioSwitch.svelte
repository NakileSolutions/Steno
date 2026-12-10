<script lang="ts">
  // « Conserver l'audio » switch (D-004), with the reminder about the participants' consent next to
  // it. Used on the Live screen and on a planned meeting's page.
  import { t } from '../i18n.svelte';
  import Icon from './Icon.svelte';

  let { on, change, disabled = false }: { on: boolean; change: (on: boolean) => void; disabled?: boolean } = $props();
</script>

<div class="keep">
  <label class="row sw">
    <input type="checkbox" class="switch" role="switch" checked={on} {disabled} onchange={(e) => change(e.currentTarget.checked)} />
    <span><Icon name="speaker" size={13} /> {t('Conserver l’audio de la réunion')}</span>
    {#if on}<span class="badge accent">{t('Audio conservé')}</span>{/if}
  </label>
  <p class="small faint consent">
    {t('Pour réécouter une phrase depuis la transcription. L’audio reste sur cet ordinateur, sans les apartés. Informez les participants que la réunion est enregistrée et obtenez leur accord.')}
  </p>
</div>

<style>
  .keep { display: flex; flex-direction: column; gap: 2px; }
  .sw { gap: 8px; align-items: center; cursor: pointer; }
  .sw span { display: inline-flex; align-items: center; gap: 5px; }
  .consent { margin: 0 0 0 44px; max-width: 640px; }
</style>
