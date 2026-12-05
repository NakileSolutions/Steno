<script lang="ts">
  import SettingsRow from '../../lib/components/SettingsRow.svelte';
  import type { Settings } from '../../lib/types';
  import { t } from '../../lib/i18n.svelte';
  import { isLinux } from '../../lib/platform';
  import { roving } from '../../lib/roving';
  let { settings = $bindable() }: { settings: Settings } = $props();

  const patternError = $derived.by(() => {
    try {
      new RegExp(settings.profile.jira_key_pattern);
      return null;
    } catch {
      return t('Expression régulière invalide.');
    }
  });
</script>

<SettingsRow label={t('Langue')} hint={t('Interface et comptes rendus. Auto suit la langue du système.')} for="p-lang">
    <select id="p-lang" aria-describedby="p-lang-desc" class="input w" value={settings.profile.language ?? 'auto'} onchange={(e) => (settings.profile.language = e.currentTarget.value as 'auto' | 'fr' | 'en')}>
      <option value="auto">{t('Auto')}</option>
      <option value="fr">Français</option>
      <option value="en">English</option>
    </select>
</SettingsRow>
<SettingsRow label={t('Apparence')} hint={t('Auto suit le réglage du système.')}>
    <div class="seg-ctl" role="radiogroup" aria-label={t('Apparence')} use:roving>
      {#each [['auto', t('Auto')], ['light', t('Clair')], ['dark', t('Sombre')]] as [v, l] (v)}
        <button role="radio" aria-checked={(settings.profile.theme ?? 'auto') === v} onclick={() => (settings.profile.theme = v as 'auto' | 'light' | 'dark')}>{l}</button>
      {/each}
    </div>
</SettingsRow>

<SettingsRow label={t('Ouverture de session')} hint={isLinux ? t('Sténo démarre dans la barre d’état, sans fenêtre. Il n’écoute que lorsque vous démarrez l’écoute.') : t('Sténo démarre dans la barre des menus, sans fenêtre. Il n’écoute que lorsque vous démarrez l’écoute.')}>
    <label class="check toggle"><span>{t('Ouvrir Sténo à l’ouverture de session')}</span><input class="switch" type="checkbox" role="switch" checked={settings.profile.launch_at_login ?? true} onchange={(e) => (settings.profile.launch_at_login = e.currentTarget.checked)} /></label>
</SettingsRow>

<div class="field">
  <div class="field-label">{t('Raccourci de recherche')}<span class="hint" id="slash-search-hint">{t('Sans modificateur : désactivez-le si vous tapez « / » par erreur ou utilisez la dictée vocale (Contrôle vocal…).')}</span></div>
  <div class="field-body">
    <label class="check toggle"><span>{t('Touche « / » pour chercher')}</span><input class="switch" type="checkbox" role="switch" aria-describedby="slash-search-hint" checked={settings.profile.slash_search ?? true} onchange={(e) => (settings.profile.slash_search = e.currentTarget.checked)} /></label>
  </div>
</div>

<p class="intro muted">{t('Aide l’agent à rédiger les comptes rendus (« Moi » = vous). Le nom n’est jamais exporté.')}</p>
<SettingsRow label={t('Nom')} for="p-name">
  <input id="p-name" class="input w" bind:value={settings.profile.name} />
</SettingsRow>
<SettingsRow label={t('Rôle')} for="p-role">
  <input id="p-role" class="input w" bind:value={settings.profile.role} placeholder={t('Ex. développeuse back-end')} />
</SettingsRow>
<SettingsRow label={t('Équipe')} for="p-team">
  <input id="p-team" class="input w" bind:value={settings.profile.team} />
</SettingsRow>
<SettingsRow label={t('Motif des clés Jira')} hint={t('Expression régulière.')} for="p-jira">
    <input id="p-jira" aria-describedby="p-jira-desc" class="input w mono" bind:value={settings.profile.jira_key_pattern} aria-invalid={!!patternError} />
    {#if patternError}<p class="small err">{patternError}</p>{/if}
</SettingsRow>

<style>
  .intro { margin: 20px 0 0; line-height: 1.5; }
  .w { max-width: 320px; }
  .err { color: var(--err); }
</style>
