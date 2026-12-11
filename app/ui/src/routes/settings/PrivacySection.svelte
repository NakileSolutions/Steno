<script lang="ts">
  import SettingsRow from '../../lib/components/SettingsRow.svelte';
  import { api } from '../../lib/api';
  import type { Settings } from '../../lib/types';
  import { confirmDialog, copyText, toast, toastError } from '../../lib/ui.svelte';
  import { navigate } from '../../lib/router.svelte';
  import { clearOpened } from '../../lib/opened.svelte';
  import Icon from '../../lib/components/Icon.svelte';
  import TagInput from '../../lib/components/TagInput.svelte';
  import NumberInput from '../../lib/components/NumberInput.svelte';
  import { defaultConsentMessage } from '../../lib/listening';
  import { participantNotice } from '../../lib/participantNotice';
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

  /** Copies the detailed notice for a meeting invitation, with the retention settings shown above. */
  async function copyNotice(lang: 'fr' | 'en') {
    if (await copyText(participantNotice(lang, settings.privacy))) toast(t('Avis copié : collez-le dans l’invitation à la réunion.'));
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

<SettingsRow label={t('Audio')} hint={t('L’audio n’est jamais en base ; tampon temporaire seulement.')} for="audio-ret">
    <label class="row small">{t('Conserver l’audio')} <NumberInput id="audio-ret" aria-describedby="audio-ret-desc" class="input num" min={0} max={30} bind:value={settings.privacy.audio_retention_days} /> {t('jours')} <span class="faint">{t('(0 = supprimé après traitement)')}</span></label>
</SettingsRow>
<SettingsRow label={t('Réécoute des réunions')} hint={t('Pour réécouter une phrase depuis la transcription. Une seule piste compacte, sans les apartés, qui reste sur cet ordinateur : jamais exportée, partagée ni envoyée à une IA, et jamais pour une réunion confidentielle.')}>
    <label class="check toggle"><span>{t('Conserver l’audio des nouvelles réunions')}</span><input class="switch" type="checkbox" role="switch" bind:checked={settings.privacy.keep_meeting_audio} /></label>
    <p class="small faint">{t('Modifiable pour chaque réunion. Informez les participants que la réunion est enregistrée et obtenez leur accord. Supprimé avec la réunion et par la durée de conservation des transcriptions.')}</p>
</SettingsRow>
<SettingsRow label={t('Transcriptions')} hint={t('Les comptes rendus sont conservés.')}>
    <label class="check toggle"><span>{t('Conserver indéfiniment')}</span><input class="switch" type="checkbox" role="switch" checked={keepForever} onchange={(e) => setKeepForever(e.currentTarget.checked)} /></label>
    {#if !keepForever}
      <label class="row small">{t('Supprimer après')} <NumberInput id="transcript-ret" class="input num" min={1} bind:value={settings.privacy.transcript_retention_days} /> {t('jours')}</label>
    {/if}
</SettingsRow>
<SettingsRow label={t('Export automatique')} hint={t('Un fichier markdown par réunion terminée.')}>
    <div class="row">
      <span class="path mono small grow ellipsis">{settings.privacy.auto_export_dir ?? t('Désactivé')}</span>
      <button class="btn sm" onclick={pickExport}><Icon name="folder" size={13} />{t('Choisir…')}</button>
      {#if settings.privacy.auto_export_dir}<button class="btn sm ghost" onclick={() => (settings.privacy.auto_export_dir = null)}>{t('Désactiver')}</button>{/if}
    </div>
    {#if settings.privacy.auto_export_dir}
      <label class="check toggle"><span>{t('Format coffre de notes (Obsidian…)')}</span><input class="switch" type="checkbox" role="switch" bind:checked={settings.privacy.auto_export_vault} /></label>
      <p class="small faint">{t('Noms de fichiers lisibles avec la date et le titre, en-tête YAML (date, projet, participants, durée), actions en cases à cocher. Les fichiers déjà écrits sont réécrits dans le nouveau format.')}</p>
      {#if settings.privacy.auto_export_vault}
        <label class="check toggle"><span>{t('Liens [[…]] vers le projet et les participants')}</span><input class="switch" type="checkbox" role="switch" bind:checked={settings.privacy.auto_export_wikilinks} /></label>
      {/if}
    {/if}
</SettingsRow>
<SettingsRow label={t('Prévenir les participants')} hint={t('Le RGPD impose d’informer les personnes transcrites. Le message se copie depuis la vue En direct, pour le coller dans le chat de l’appel.')} for="consent-msg">
    <label class="check toggle"><span>{t('Le rappeler au début de chaque écoute')}</span><input class="switch" type="checkbox" role="switch" bind:checked={settings.privacy.consent_reminder} /></label>
    <textarea id="consent-msg" aria-describedby="consent-msg-desc" class="input" rows="4" maxlength="2000" bind:value={settings.privacy.consent_message}></textarea>
    <button class="btn sm ghost" type="button" onclick={() => (settings.privacy.consent_message = defaultConsentMessage())}>{t('Revenir au message par défaut')}</button>
    <p class="small faint">{t('Avis détaillé pour une invitation : ce que fait Sténo, la durée de conservation réglée ci-dessus et comment demander la suppression. Ce n’est pas un avis juridique.')}</p>
    <div class="row">
      <button class="btn sm" type="button" onclick={() => copyNotice('fr')}><Icon name="copy" size={13} />{t('Copier l’avis en français')}</button>
      <button class="btn sm" type="button" onclick={() => copyNotice('en')}><Icon name="copy" size={13} />{t('Copier l’avis en anglais')}</button>
    </div>
</SettingsRow>
<SettingsRow label={t('Réunions exclues')} hint={t('Transcrites, mais marquées confidentielles si le titre contient l’un de ces mots.')}>
  <TagInput bind:values={settings.privacy.excluded_titles} label={t('Titres exclus')} placeholder={t('Ex. RH, médical…')} />
</SettingsRow>
<SettingsRow label={t('Réunions confidentielles')} hint={t('Aucun appel à une IA qui quitte l’ordinateur : ni agent IA, ni agent de secours, ni corrélation, ni question, ni export automatique.')}>
    <label class="check toggle"><span>{t('Compte rendu local pour les réunions confidentielles')}</span><input class="switch" type="checkbox" role="switch" bind:checked={settings.privacy.confidential_local_summary} /></label>
    <p class="small faint">{t('Rédigé sur cet ordinateur par l’IA locale, jamais par l’agent IA choisi. Il faut un modèle téléchargé (Réglages → Agent IA → IA locale) ; sinon, pas de compte rendu.')}</p>
</SettingsRow>
<SettingsRow label={t('Tout supprimer')} class="danger-zone">
    <p class="muted small">{t('Efface toutes les données de Sténo sur cet ordinateur. Les réglages sont conservés.')}</p>
    <div><button class="btn danger" onclick={wipe}><Icon name="trash" size={14} />{t('Tout supprimer…')}</button></div>
</SettingsRow>

<style>
  /* The number fields are rendered by NumberInput. */
  .row.small :global(.num) { width: 70px; height: 24px; }
  .row.small { gap: 6px; }
  .path { height: 28px; display: flex; align-items: center; padding: 0 10px; background: var(--surface-2); border-radius: 7px; color: var(--text-2); }
  /* The row is rendered by SettingsRow. */
  :global(.field.danger-zone) { margin-top: 28px; border-color: color-mix(in srgb, var(--err) 30%, transparent) !important; }
  :global(.field.danger-zone > .field-label) { color: var(--err); }
</style>
