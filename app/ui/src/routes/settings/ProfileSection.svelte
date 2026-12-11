<script lang="ts">
  import SettingsRow from '../../lib/components/SettingsRow.svelte';
  import type { Settings } from '../../lib/types';
  import { t } from '../../lib/i18n.svelte';
  import { isLinux, isWindows } from '../../lib/platform';
  import { roving } from '../../lib/roving';
  import Icon from '../../lib/components/Icon.svelte';
  import Logo from '../../lib/Logo.svelte';
  import { COLOR_THEMES, DEFAULT_THEME, shownAppIcon } from '../../lib/themes';
  import { APP_ICONS, THEME_ICON } from '../../lib/appIcons';
  let { settings = $bindable() }: { settings: Settings } = $props();

  // The theme cards show the version the Appearance setting picks (Auto: the system's).
  const darkQuery = typeof matchMedia === 'function' ? matchMedia('(prefers-color-scheme: dark)') : null;
  let systemDark = $state(darkQuery?.matches ?? false);
  $effect(() => {
    if (!darkQuery) return;
    const changed = () => (systemDark = darkQuery.matches);
    darkQuery.addEventListener('change', changed);
    return () => darkQuery.removeEventListener('change', changed);
  });
  const scheme = $derived(settings.profile.theme === 'dark' || (settings.profile.theme !== 'light' && systemDark) ? 'dark' : 'light');
  const themeIcon = $derived(shownAppIcon(THEME_ICON, settings.profile.color_theme));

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
<SettingsRow label={t('Thème')} hint={t('Barre latérale, fonds, texte et boutons, en clair comme en sombre. Chaque thème garde les contrastes de lecture (WCAG AA ; AAA pour Contraste élevé).')}>
    <div class="choices themes" role="radiogroup" aria-label={t('Thème')} use:roving>
      {#each COLOR_THEMES as th (th.id)}
        {@const on = (settings.profile.color_theme ?? DEFAULT_THEME) === th.id}
        {@const p = th.preview[scheme]}
        <button class="choice" role="radio" aria-checked={on} onclick={() => (settings.profile.color_theme = th.id)}>
          <span class="card" style="--p-side: {p.side}; --p-bg: {p.bg}; --p-surface: {p.surface}; --p-line: {p.line}; --p-accent: {p.accent}" aria-hidden="true">
            <span class="p-side"><i></i><i></i><i></i></span>
            <span class="p-main"><span class="p-box"><i></i><i class="short"></i><b></b></span></span>
            {#if on}<span class="p-check"><Icon name="check" size={11} stroke={2.6} /></span>{/if}
          </span>
          <span class="name">{t(th.label)}</span>
        </button>
      {/each}
    </div>
</SettingsRow>
<SettingsRow label={t('Icône de l’app')} hint={isLinux ? t('Sur les fenêtres de Sténo, selon le bureau (GNOME sous Wayland garde l’icône d’origine).') : isWindows ? t('Sur les fenêtres de Sténo, tant qu’il est ouvert. Le menu Démarrer garde l’icône d’origine.') : t('Dans le Dock, tant que Sténo est ouvert. Le Finder garde l’icône d’origine.')}>
    <div class="choices" role="radiogroup" aria-label={t('Icône de l’app')} use:roving>
      {#each [{ id: THEME_ICON, label: 'Assortie au thème' }, ...APP_ICONS] as i (i.id)}
        {@const on = (settings.profile.app_icon ?? THEME_ICON) === i.id}
        <button class="choice" role="radio" aria-checked={on} onclick={() => (settings.profile.app_icon = i.id)}>
          <span class="tile"><Logo size={40} tile icon={i.id === THEME_ICON ? themeIcon : i.id} /></span>
          <span class="name">{t(i.label)}</span>
        </button>
      {/each}
    </div>
</SettingsRow>

<SettingsRow label={t('Ouverture de session')} hint={isLinux ? t('Sténo démarre dans la barre d’état, sans fenêtre. Il n’écoute que lorsque vous démarrez l’écoute.') : isWindows ? t('Sténo démarre dans la zone de notification, sans fenêtre. Il n’écoute que lorsque vous démarrez l’écoute.') : t('Sténo démarre dans la barre des menus, sans fenêtre. Il n’écoute que lorsque vous démarrez l’écoute.')}>
    <label class="check toggle"><span>{t('Ouvrir Sténo à l’ouverture de session')}</span><input class="switch" type="checkbox" role="switch" checked={settings.profile.launch_at_login ?? true} onchange={(e) => (settings.profile.launch_at_login = e.currentTarget.checked)} /></label>
</SettingsRow>

<SettingsRow label={t('Raccourci de recherche')} hint={t('Sans modificateur : désactivez-le si vous tapez « / » par erreur ou utilisez la dictée vocale (Contrôle vocal…).')}>
    <label class="check toggle"><span>{t('Touche « / » pour chercher')}</span><input class="switch" type="checkbox" role="switch" checked={settings.profile.slash_search ?? true} onchange={(e) => (settings.profile.slash_search = e.currentTarget.checked)} /></label>
</SettingsRow>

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
  .choices { display: flex; flex-wrap: wrap; gap: 4px; max-width: 520px; }
  .choice {
    all: unset;
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 5px;
    min-width: 64px;
    padding: 6px 4px;
    border-radius: var(--radius);
    cursor: pointer;
    color: var(--text-2);
    font-size: var(--fs-meta);
  }
  .choice:hover { background: var(--hover); }
  .choice:focus-visible { outline: 2px solid var(--focus); outline-offset: 1px; }
  .choice[aria-checked='true'] { color: var(--text); font-weight: 600; }
  .themes { gap: 6px 4px; }
  .themes .choice { min-width: 0; width: 100px; }
  /* A small window in the theme's colours: its sidebar, and a card with two lines and a button. */
  .card {
    position: relative;
    display: flex;
    width: 88px;
    height: 58px;
    border-radius: 8px;
    overflow: hidden;
    background: var(--p-bg);
    box-shadow: inset 0 0 0 1px var(--line-strong);
    --p-bar: rgba(255, 255, 255, 0.34);
  }
  .p-side { display: flex; flex-direction: column; gap: 4px; width: 24px; padding: 9px 5px; box-sizing: border-box; background: var(--p-side); }
  .p-side i { display: block; height: 3px; border-radius: 2px; background: var(--p-bar); }
  .p-side i:first-child { background: var(--p-accent); }
  .p-main { flex: 1; padding: 9px 7px; }
  .p-box { display: flex; flex-direction: column; gap: 4px; height: 100%; box-sizing: border-box; padding: 6px; border-radius: 5px; background: var(--p-surface); box-shadow: inset 0 0 0 1px var(--p-line); }
  .p-box i { display: block; height: 3px; border-radius: 2px; background: var(--p-line); }
  .p-box i.short { width: 60%; }
  .p-box b { display: block; width: 22px; height: 7px; margin-top: auto; border-radius: 3px; background: var(--p-accent); }
  .p-check { position: absolute; top: 4px; right: 4px; display: grid; place-items: center; width: 16px; height: 16px; border-radius: 50%; background: var(--text); color: var(--surface); }
  .tile { display: block; border-radius: 10px; }
  /* The chosen one: a ring in the text colour (not the accent), besides the check and the weight. */
  .choice[aria-checked='true'] .card,
  .choice[aria-checked='true'] .tile { box-shadow: 0 0 0 2px var(--surface), 0 0 0 4px var(--text); }
  .intro { margin: 20px 0 0; line-height: 1.5; }
  .w { max-width: 320px; }
  .err { color: var(--err); }
</style>
