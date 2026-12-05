<script lang="ts">
  import { api } from '../../lib/api';
  import type { Settings } from '../../lib/types';
  import { confirmDialog, toast, toastError } from '../../lib/ui.svelte';
  import { navigate } from '../../lib/router.svelte';
  import { clearOpened } from '../../lib/opened.svelte';
  import Icon from '../../lib/components/Icon.svelte';
  import TagInput from '../../lib/components/TagInput.svelte';
  import NumberInput from '../../lib/components/NumberInput.svelte';
  import { defaultConsentMessage } from '../../lib/listening';
  import { t } from '../../lib/i18n.svelte';

  let { settings = $bindable() }: { settings: Settings } = $props();

  // Read from the settings, so that "Annuler" also brings the switch back (#472).
  const keepForever = $derived(settings.privacy.transcript_retention_days === null);
  /** The number of days shown again when "Conserver indéfiniment" is turned off. */
  let lastRetention = 90;
  function setKeepForever(on: boolean) {
    if (on) {
      lastRetention = settings.privacy.transcript_retention_days ?? lastRetention;
      settings.privacy.transcript_retention_days = null;
    } else {
      settings.privacy.transcript_retention_days = lastRetention;
    }
  }

  async function pickExport() {
    try {
      const p = await api.pickFolder();
      if (p) settings.privacy.auto_export_dir = p;
    } catch (e) {
      toastError(e);
    }
  }

  async function wipe() {
    if (!(await confirmDialog({
      title: t('Tout supprimer ?'),
      message: t('Toutes les réunions, transcriptions, comptes rendus, demandes, notes et projets, les dépôts et connecteurs enregistrés, ainsi que les sauvegardes et les journaux de Sténo, seront effacés de cet ordinateur. Les réglages sont conservés, comme l’historique que votre agent IA garde de son côté. Cette action est irréversible.'),
      confirm: t('Continuer'),
      danger: true,
    }))) return;
    if (!(await confirmDialog({
      title: t('Confirmation finale'),
      message: t('Dernière vérification avant l’effacement définitif.'),
      confirm: t('Tout supprimer'),
      danger: true,
      typeToConfirm: t('SUPPRIMER'),
    }))) return;
    try {
      await api.deleteAllData();
      // The meetings remembered for the palette: their ids hold their dates and titles.
      clearOpened();
      toast(t('Toutes les données ont été supprimées.'));
      navigate('/meetings');
    } catch (e) {
      toastError(e);
    }
  }
</script>

<div class="field">
  <label class="field-label" for="audio-ret">{t('Audio')}<span class="hint">{t('L’audio n’est jamais en base ; tampon temporaire seulement.')}</span></label>
  <div class="field-body">
    <label class="row small">{t('Conserver l’audio')} <NumberInput id="audio-ret" class="input num" min={0} max={30} bind:value={settings.privacy.audio_retention_days} /> {t('jours')} <span class="faint">{t('(0 = supprimé après traitement)')}</span></label>
  </div>
</div>
<div class="field">
  <div class="field-label">{t('Transcriptions')}<span class="hint">{t('Les comptes rendus sont conservés.')}</span></div>
  <div class="field-body">
    <label class="check toggle"><span>{t('Conserver indéfiniment')}</span><input class="switch" type="checkbox" role="switch" checked={keepForever} onchange={(e) => setKeepForever(e.currentTarget.checked)} /></label>
    {#if !keepForever}
      <label class="row small">{t('Supprimer après')} <NumberInput id="transcript-ret" class="input num" min={1} bind:value={settings.privacy.transcript_retention_days} /> {t('jours')}</label>
    {/if}
  </div>
</div>
<div class="field">
  <div class="field-label">{t('Export automatique')}<span class="hint">{t('Un fichier markdown par réunion terminée.')}</span></div>
  <div class="field-body">
    <div class="row">
      <span class="path mono small grow ellipsis">{settings.privacy.auto_export_dir ?? t('Désactivé')}</span>
      <button class="btn sm" onclick={pickExport}><Icon name="folder" size={13} />{t('Choisir…')}</button>
      {#if settings.privacy.auto_export_dir}<button class="btn sm ghost" onclick={() => (settings.privacy.auto_export_dir = null)}>{t('Désactiver')}</button>{/if}
    </div>
  </div>
</div>
<div class="field">
  <label class="field-label" for="consent-msg">{t('Prévenir les participants')}<span class="hint">{t('Le RGPD impose d’informer les personnes transcrites. Le message se copie depuis la vue En direct, pour le coller dans le chat de l’appel.')}</span></label>
  <div class="field-body">
    <label class="check toggle"><span>{t('Le rappeler au début de chaque écoute')}</span><input class="switch" type="checkbox" role="switch" bind:checked={settings.privacy.consent_reminder} /></label>
    <textarea id="consent-msg" class="input" rows="4" maxlength="2000" bind:value={settings.privacy.consent_message}></textarea>
    <button class="btn sm ghost" type="button" onclick={() => (settings.privacy.consent_message = defaultConsentMessage())}>{t('Revenir au message par défaut')}</button>
  </div>
</div>
<div class="field">
  <div class="field-label">{t('Réunions exclues')}<span class="hint">{t('Transcrites, mais marquées confidentielles si le titre contient l’un de ces mots.')}</span></div>
  <div class="field-body"><TagInput bind:values={settings.privacy.excluded_titles} label={t('Titres exclus')} placeholder={t('Ex. RH, médical…')} /></div>
</div>
<div class="field">
  <div class="field-label">{t('Réunions confidentielles')}<span class="hint">{t('Aucun appel à une IA qui quitte l’ordinateur : ni agent IA, ni agent de secours, ni corrélation, ni question, ni export automatique.')}</span></div>
  <div class="field-body">
    <label class="check toggle"><span>{t('Compte rendu local pour les réunions confidentielles')}</span><input class="switch" type="checkbox" role="switch" bind:checked={settings.privacy.confidential_local_summary} /></label>
    <p class="small faint">{t('Rédigé sur cet ordinateur par l’IA locale, jamais par l’agent IA choisi. Il faut un modèle téléchargé (Réglages → Agent IA → IA locale) ; sinon, pas de compte rendu.')}</p>
  </div>
</div>
<div class="field danger-zone">
  <div class="field-label">{t('Tout supprimer')}</div>
  <div class="field-body">
    <p class="muted small">{t('Efface toutes les données de Sténo sur cet ordinateur. Les réglages sont conservés.')}</p>
    <div><button class="btn danger" onclick={wipe}><Icon name="trash" size={14} />{t('Tout supprimer…')}</button></div>
  </div>
</div>

<style>
  /* The number fields are rendered by NumberInput. */
  .row.small :global(.num) { width: 70px; height: 24px; }
  .row.small { gap: 6px; }
  .path { height: 28px; display: flex; align-items: center; padding: 0 10px; background: var(--surface-2); border-radius: 7px; color: var(--text-2); }
  .danger-zone { margin-top: 28px; border-color: color-mix(in srgb, var(--err) 30%, transparent) !important; }
  .danger-zone > .field-label { color: var(--err); }
</style>
