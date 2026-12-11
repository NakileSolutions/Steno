<script lang="ts">
  import { onMount } from 'svelte';
  import { api, isTauri, onEvent, openExternal } from '../lib/api';
  import { setPrefs } from '../lib/prefs.svelte';
  import { normalizeSettings, withLocalizedConsent } from '../lib/listening';
  import { mergeEdits } from '../lib/merge';
  import { router, setLeaveGuard, setQuery } from '../lib/router.svelte';
  import { SETTINGS_SECTIONS } from '../lib/sections';
  import type { Settings } from '../lib/types';
  import { choiceDialog, toast, toastError } from '../lib/ui.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import AgentSection from './settings/AgentSection.svelte';
  import ReposSection from './settings/ReposSection.svelte';
  import ConnectorsSection from './settings/ConnectorsSection.svelte';
  import CorrelationSection from './settings/CorrelationSection.svelte';
  import VoiceSection from './settings/VoiceSection.svelte';
  import AudioSection from './settings/AudioSection.svelte';
  import PrivacySection from './settings/PrivacySection.svelte';
  import Permissions from '../lib/components/Permissions.svelte';
  import ProfileSection from './settings/ProfileSection.svelte';
  import ReportsSection from './settings/ReportsSection.svelte';
  import UpdatesSection from './settings/UpdatesSection.svelte';
  import ImportSection from './settings/ImportSection.svelte';
  import { version } from '../../package.json';
  const SITE = 'https://getsteno.app';
  import { t } from '../lib/i18n.svelte';
  import { isLinux, isWindows, modKey } from '../lib/platform';
  import DesktopShortcuts from '../lib/components/DesktopShortcuts.svelte';

  let settings = $state<Settings | null>(null);
  let saved = $state('');
  let saving = $state(false);
  /** Settings changed elsewhere also changed a field being edited here (the user's value was kept). */
  let conflict = $state(false);
  /** Settings announced by the core while a save was in progress, handled once it ends. */
  let pending: Settings | null = null;

  const section = $derived(SETTINGS_SECTIONS.find((s) => s.id === router.route.query.section) ?? SETTINGS_SECTIONS[0]);
  const dirty = $derived(!!settings && JSON.stringify(settings) !== saved);
  /** Sections enregistrées immédiatement (tables à part), sans bouton Enregistrer. */
  const immediate = $derived(section.id === 'repos' || section.id === 'connectors' || section.id === 'import' || section.id === 'permissions');
  $effect(() => {
    if (!dirty) conflict = false;
  });

  onMount(async () => {
    try {
      // A never-edited consent message is shown in the interface language (not a change to save).
      const s = withLocalizedConsent(await api.getSettings());
      settings = s;
      saved = JSON.stringify(s);
    } catch (e) {
      toastError(e);
    }
  });
  onMount(() => onEvent('steno://settings', external));
  // Closing the window only hides it, and the app destroys a window left hidden: it keeps this one
  // while there are changes to lose (neither the leave guard nor `beforeunload` runs then).
  $effect(() => {
    if (!dirty) return;
    api.setUnsavedChanges(true).catch(() => {});
    return () => void api.setUnsavedChanges(false).catch(() => {});
  });
  // Leaving the screen would throw the changes away: ask first (moving between sections keeps them).
  onMount(() => setLeaveGuard((next) => next.parts[0] === 'settings' || !dirty || leave()));

  /** Whether to leave the screen with unsaved changes: saved first, or thrown away. */
  async function leave(): Promise<boolean> {
    // "Enregistrer" clicked just before leaving: once saved, nothing is lost.
    if (saveRun) {
      await saveRun;
      if (!dirty) return true;
    }
    const choice = await choiceDialog({
      title: t('Enregistrer les modifications des réglages ?'),
      message: t('Si vous quittez les réglages sans les enregistrer, vos modifications seront perdues.'),
      confirm: t('Enregistrer'),
      alternative: t('Ne pas enregistrer'),
    });
    if (choice === 'alternative') return true;
    return choice === 'confirm' && (await save());
  }

  /**
   * Settings applied by the core: this screen's own save, or settings changed elsewhere (another
   * window, `steno settings import`) while this screen is open. Without edits, they are shown as
   * they are. With edits, the fields the user did not touch take the new values and the edited
   * fields keep the user's, so the next save neither loses the edits nor overwrites the outside
   * change of the other fields; a field changed on both sides shows a notice.
   */
  function external(raw: Settings) {
    if (saving) {
      pending = raw;
      return;
    }
    const s = withLocalizedConsent(normalizeSettings(raw));
    const json = JSON.stringify(s);
    if (!settings || json === saved) return;
    if (!dirty) {
      settings = s;
    } else {
      const m = mergeEdits(JSON.parse(saved) as Settings, $state.snapshot(settings) as Settings, s);
      settings = m.value;
      if (m.conflicts.length) conflict = true;
    }
    saved = json;
  }

  /** The save in progress, waited for before asking whether to leave. */
  let saveRun: Promise<boolean> | null = null;

  /** Saves the changes; `false` when they could not be saved (the error is shown). */
  async function save(): Promise<boolean> {
    const run = persist();
    saveRun = run;
    try {
      return await run;
    } finally {
      if (saveRun === run) saveRun = null;
    }
  }

  async function persist(): Promise<boolean> {
    if (!settings) return false;
    saving = true;
    try {
      const r = await api.saveSettings($state.snapshot(settings) as Settings);
      setPrefs(r);
      const s = withLocalizedConsent(r);
      settings = s;
      saved = JSON.stringify(s);
      toast(t('Réglages enregistrés.'));
      return true;
    } catch (e) {
      toastError(e);
      return false;
    } finally {
      saving = false;
      const p = pending;
      pending = null;
      if (p) external(p);
    }
  }
  function revert() {
    if (saved) settings = JSON.parse(saved);
  }
  function replaced(r: Settings) {
    setPrefs(r);
    const s = withLocalizedConsent(r);
    settings = s;
    saved = JSON.stringify(s);
  }

  function onkeydown(e: KeyboardEvent) {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's') {
      e.preventDefault();
      if (dirty) save();
    }
  }

  /** In a browser (HTTP backend), closing or reloading the page with unsaved changes asks first. */
  function onbeforeunload(e: BeforeUnloadEvent) {
    if (dirty && !isTauri) e.preventDefault();
  }
</script>

<svelte:window {onkeydown} {onbeforeunload} />

<div class="settings">
  <header class="shead row">
    <span class="sic"><Icon name={section.icon} size={18} /></span>
    <h1 class="grow">{t(section.label)}</h1>
    <select class="input secsel" value={section.id} onchange={(e) => setQuery({ section: e.currentTarget.value })} aria-label={t('Section des réglages')}>
      {#each SETTINGS_SECTIONS as s (s.id)}<option value={s.id}>{t(s.label)}</option>{/each}
    </select>
    {#if dirty}
      <span class="unsaved small"><span class="udot" aria-hidden="true"></span>{t('Modifications non enregistrées')}</span>
      <button class="btn" onclick={revert}>{t('Annuler')}</button>
    {/if}
    {#if !immediate || dirty}
      <button class="btn primary" onclick={save} disabled={!dirty || saving} title={t('Enregistrer ({k})', { k: `${modKey}S` })}>{saving ? t('Enregistrement…') : t('Enregistrer')}</button>
    {/if}
  </header>
  {#if conflict}
    <div class="conflict small row" role="status" data-settings-conflict>
      <span class="grow">{t('Certains réglages que vous modifiez ont aussi changé ailleurs : enregistrer gardera vos valeurs.')}</span>
      <button class="btn" onclick={revert} title={t('Abandonner vos modifications et afficher les réglages actuels')}>{t('Recharger')}</button>
    </div>
  {/if}

  <div class="sbody scroll">
    <div class="inner">
      {#if settings}
        {#if section.id === 'agent'}<AgentSection bind:settings={settings} />
        {:else if section.id === 'repos'}<ReposSection />
        {:else if section.id === 'connectors'}<ConnectorsSection provider={settings.agent.provider} />
        {:else if section.id === 'correlation'}<CorrelationSection bind:settings={settings} />
        {:else if section.id === 'voice'}<VoiceSection bind:settings={settings} ensureSaved={async () => { if (dirty) await save(); }} />
        {:else if section.id === 'audio'}<AudioSection bind:settings={settings} />
        {:else if section.id === 'permissions'}
          <section class="perm-sec">
            {#if isLinux}
              <p class="muted">{t('Serveur son et capture audio. Sous Linux, aucune autorisation n’est à accorder.')}</p>
              <Permissions />
              <DesktopShortcuts shortcuts={settings.audio.shortcuts} always />
            {:else if isWindows}
              <p class="muted">{t('Accès au micro et capture du son des apps. Sous Windows, seul le micro demande une autorisation, dans les Paramètres Windows.')}</p>
              <Permissions />
            {:else}
              <p class="muted">{t('Droits accordés à Sténo par macOS. Un droit refusé ne peut être rétabli que dans les Réglages Système.')}</p>
              <Permissions />
            {/if}
          </section>
        {:else if section.id === 'reports'}<ReportsSection bind:settings={settings} />
        {:else if section.id === 'updates'}<UpdatesSection bind:settings={settings} />
        {:else if section.id === 'privacy'}<PrivacySection bind:settings={settings} />
        {:else if section.id === 'profile'}<ProfileSection bind:settings={settings} />
        {:else}<ImportSection onimported={replaced} {dirty} />{/if}
      {:else}
        <div class="skel" aria-hidden="true">
          {#each [0, 1, 2] as k (k)}<div class="sk-row"><span class="skeleton" style="width: 30%"></span><span class="skeleton" style="width: {60 - k * 12}%"></span></div>{/each}
        </div>
      {/if}
      <p class="credit">
        Sténo {version} ·
        <a href={SITE} onclick={(e) => { e.preventDefault(); openExternal(SITE); }} title={t('Site de Sténo')}>getsteno.app</a>
      </p>
    </div>
  </div>
</div>

<style>
  .settings { display: flex; flex-direction: column; height: 100%; min-height: 0; }
  .shead { gap: 12px; padding: 18px 40px 16px; border-bottom: 1px solid var(--line); background: var(--bg); flex: none; min-height: 68px; }
  .shead h1 { font-size: var(--fs-h2); }
  .sic { width: 32px; height: 32px; border-radius: 9px; display: grid; place-items: center; background: var(--side-bg); color: #e6e9ff; box-shadow: 0 1px 2px rgba(0, 0, 0, 0.18), inset 0 0 0 1px rgba(255, 255, 255, 0.06); flex: none; }
  .secsel { width: auto; height: 28px; font-size: 12.5px; display: none; }
  :global(.shell.collapsed) .secsel { display: block; }
  .unsaved { display: inline-flex; align-items: center; gap: 7px; color: var(--warn); font-weight: 500; animation: appear var(--t) var(--ease); }
  .conflict { gap: 12px; padding: 8px 40px; border-bottom: 1px solid var(--line); background: var(--accent-soft); color: var(--text-2); flex: none; }
  .udot { width: 7px; height: 7px; border-radius: 50%; background: currentColor; }
  .sbody { flex: 1; min-height: 0; }
  .inner { max-width: 880px; padding: 4px 40px 64px; }
  .perm-sec { display: flex; flex-direction: column; gap: 14px; margin-top: 20px; }
  .credit { margin-top: 40px; text-align: center; font-size: 11.5px; color: var(--text-3); letter-spacing: 0.01em; }
  .credit a { color: inherit; text-decoration: underline; text-underline-offset: 2px; }
  .credit a:hover { color: var(--text-2); }
  .skel { margin-top: 20px; padding: 20px; border-radius: var(--radius-lg); background: var(--surface); border: 1px solid var(--line); display: flex; flex-direction: column; gap: 22px; }
  .sk-row { display: grid; grid-template-columns: 200px 1fr; gap: 24px; }
  .sk-row .skeleton + .skeleton { margin-top: 0; }
</style>
