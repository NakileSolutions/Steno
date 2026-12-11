<script lang="ts">
  // Apps de visio surveillées (audio.call_apps) et proposition de démarrage (audio.auto_detect_calls).
  import { tick } from 'svelte';
  import type { Settings } from '../../lib/types';
  import { callAppId, callAppName, isBuiltinCallApp, isValidBundle, parseBundles } from '../../lib/listening';
  import Icon from '../../lib/components/Icon.svelte';
  import { t } from '../../lib/i18n.svelte';
  import { isLinux, isWindows } from '../../lib/platform';
  import { refocusList } from '../../lib/ui.svelte';

  let { settings = $bindable() }: { settings: Settings } = $props();

  let adding = $state(false);
  let name = $state('');
  let bundleText = $state('');
  let error = $state('');
  let nameInput: HTMLInputElement | undefined = $state();
  let list: HTMLElement | undefined = $state();
  let addButton: HTMLButtonElement | undefined = $state();

  const newId = $derived(callAppId(name, settings.audio.call_apps.map((a) => a.id)));

  async function open() {
    adding = true;
    error = '';
    // Focus once the form is rendered, never later: a delayed focus could land after the user
    // (or a test) moved to the next field and steal what they type.
    await tick();
    nameInput?.focus();
  }
  function cancel() {
    adding = false;
    name = '';
    bundleText = '';
    error = '';
  }
  function add(e: SubmitEvent) {
    e.preventDefault();
    const n = name.trim();
    const bundles = parseBundles(bundleText);
    if (!n) return void (error = t('Donnez un nom à l’app.'));
    if (!bundles.length)
      return void (error = isLinux
        ? t('Indiquez le nom du programme ou l’identifiant Flatpak de l’app (ex. zoom, us.zoom.Zoom).')
        : isWindows
          ? t('Indiquez le nom du programme de l’app (ex. zoom.exe).')
          : t('Indiquez l’identifiant de bundle de l’app (ex. com.example.app).'));
    const bad = bundles.find((b) => !isValidBundle(b));
    if (bad)
      return void (error = isLinux
        ? t('« {bad} » n’est pas un nom de programme ni un identifiant Flatpak (ex. zoom, us.zoom.Zoom).', { bad })
        : isWindows
          ? t('« {bad} » n’est pas un nom de programme (ex. zoom.exe).', { bad })
          : t('« {bad} » n’est pas un identifiant de bundle (ex. com.example.app).', { bad }));
    settings.audio.call_apps.push({ id: newId, name: n, bundles, enabled: true, browser: false });
    cancel();
  }
  function remove(id: string) {
    const index = settings.audio.call_apps.filter((a) => !isBuiltinCallApp(a.id)).findIndex((a) => a.id === id);
    settings.audio.call_apps = settings.audio.call_apps.filter((a) => a.id !== id);
    // The focused button went with its app: focus the next added app's, else "Ajouter une app".
    void refocusList(list, '[data-remove]', index, addButton);
  }
</script>

<h2 class="group-title">{t('Apps de visio')}</h2>
<div class="apps" role="group" aria-label={t('Apps de visio')} bind:this={list}>
  <label class="arow">
    <span class="grow">
      <span class="an">{t('Proposer de démarrer l’écoute quand un appel commence')}</span>
      <span class="sub small faint">{t('Une notification seulement : l’appel reste aussi signalé dans Sténo.')}</span>
    </span>
    <input class="switch" type="checkbox" role="switch" bind:checked={settings.audio.auto_detect_calls} />
  </label>

  {#each settings.audio.call_apps as app (app.id)}
    <div class="arow app" class:off={!app.enabled} data-app={app.id}>
      <span class="aic" aria-hidden="true"><Icon name={app.browser ? 'external' : 'phone'} size={15} /></span>
      <span class="grow">
        <span class="an"><span class="ellipsis">{callAppName(app)}</span>{#if !isBuiltinCallApp(app.id)}<span class="badge outline">{t('Ajoutée')}</span>{/if}</span>
        <span class="bundles" title={app.bundles.join('\n')}>{app.bundles.join(' · ')}</span>
        {#if app.browser}
          <span class="awarn small"><Icon name="warn" size={12} />{t('Attention : capte tout le son du navigateur, y compris les autres onglets.')}</span>
        {/if}
      </span>
      {#if !isBuiltinCallApp(app.id)}
        <button class="btn ghost sm icon" type="button" data-remove onclick={() => remove(app.id)} aria-label={t('Supprimer {name}', { name: callAppName(app) })} title={t('Supprimer')}><Icon name="trash" size={13} /></button>
      {/if}
      <input class="switch" type="checkbox" role="switch" bind:checked={app.enabled} aria-label={t('Surveiller {name}', { name: callAppName(app) })} />
    </div>
  {/each}

  {#if adding}
    <form class="arow addform" onsubmit={add} aria-label={t('Ajouter une app')}>
      <span class="aic" aria-hidden="true"><Icon name="plus" size={15} /></span>
      <div class="grow col">
        <div class="inputs">
          <label class="col"><span class="small muted">{t('Nom')}</span><input class="input" bind:this={nameInput} bind:value={name} maxlength="120" placeholder="Google Chat" oninput={() => (error = '')} /></label>
          <label class="col"><span class="small muted">{isLinux ? t('Programme ou identifiant Flatpak') : isWindows ? t('Programme') : t('Identifiant de bundle')}</span><input class="input mono" bind:value={bundleText} placeholder={isLinux ? 'zoom, us.zoom.Zoom' : isWindows ? 'zoom.exe' : 'com.example.app'} spellcheck="false" autocapitalize="off" oninput={() => (error = '')} /></label>
        </div>
        <p class="tiny faint">
          {#if name.trim()}{t('Identifiant :')} <code>{newId}</code> · {/if}{isLinux
            ? t('Plusieurs valeurs possibles, séparées par des virgules : début du nom du programme (sans casse) ou de l’identifiant Flatpak / Snap. Les processus lancés par l’app sont inclus.')
            : isWindows
              ? t('Plusieurs valeurs possibles, séparées par des virgules : début du nom du programme (sans casse, ex. zoom.exe). Les processus lancés par l’app sont inclus.')
              : t('Plusieurs préfixes possibles, séparés par des virgules. Les processus auxiliaires dont le bundle commence ainsi sont inclus.')}
        </p>
        {#if error}<p class="aerr small" role="alert">{error}</p>{/if}
        <div class="row">
          <button class="btn primary sm" type="submit">{t('Ajouter')}</button>
          <button class="btn sm" type="button" onclick={cancel}>{t('Annuler')}</button>
        </div>
      </div>
    </form>
  {:else}
    <div class="arow foot">
      <button class="btn sm" type="button" bind:this={addButton} onclick={open}><Icon name="plus" size={13} />{t('Ajouter une app')}</button>
    </div>
  {/if}
</div>
<p class="reminder small faint"><Icon name="info" size={12} />{t('L’écoute ne démarre jamais seule ; une fois lancée, le son capté est celui de l’app de l’appel en cours.')}</p>

<style>
  .group-title { margin: 24px 0 8px 4px; font-size: var(--fs-meta); font-weight: 600; color: var(--text-2); letter-spacing: 0.01em; }
  .apps {
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-sm);
    overflow: hidden;
  }
  .arow { display: flex; align-items: center; gap: 12px; padding: 12px 16px; position: relative; }
  .arow + .arow::before { content: ''; position: absolute; top: 0; left: 16px; right: 16px; border-top: 1px solid var(--line); }
  .arow.app + .arow::before, .arow.app::before { left: 56px; }
  .arow > .grow { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .an { display: inline-flex; align-items: center; gap: 8px; font-weight: 500; color: var(--text); }
  .an .badge { height: 18px; }
  .sub { line-height: 1.45; }
  .aic {
    width: 28px;
    height: 28px;
    border-radius: 8px;
    display: grid;
    place-items: center;
    flex: none;
    background: var(--accent-soft);
    color: var(--accent-text);
  }
  .off .aic { background: var(--surface-2); color: var(--text-3); }
  .off .an { color: var(--text-2); }
  .bundles { font-family: var(--mono); font-size: 11px; color: var(--text-3); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .awarn { display: inline-flex; align-items: center; gap: 6px; margin-top: 4px; color: var(--warn); font-weight: 500; }
  .foot { padding: 10px 16px; }
  .addform { align-items: flex-start; background: var(--surface-2); }
  .addform .col { gap: 6px; }
  .inputs { display: grid; grid-template-columns: 1fr 1.3fr; gap: 10px; }
  .inputs .input { height: 30px; }
  .addform code { font-family: var(--mono); color: var(--text-2); }
  .aerr { color: var(--err); }
  .reminder { display: flex; align-items: center; gap: 6px; margin: 8px 4px 0; }
</style>
