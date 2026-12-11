<script lang="ts">
  // Assistant de premier lancement (PLAN §14) : 6 étapes.
  import { onMount, tick } from 'svelte';
  import { api } from '../lib/api';
  import { prefs, setPrefs } from '../lib/prefs.svelte';
  import { navigate } from '../lib/router.svelte';
  import type { AgentInfo, Connector, Repo, Settings, TestAgentResult, WakeCheck } from '../lib/types';
  import { debounce, stripLeadingIcon } from '../lib/format';
  import { toast, toastError } from '../lib/ui.svelte';
  import Logo from '../lib/Logo.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import Translated from '../lib/components/Translated.svelte';
  import AgentLogo from '../lib/components/AgentLogo.svelte';
  import DiskReadWarning from '../lib/components/DiskReadWarning.svelte';
  import { sortAgents } from '../lib/agents';
  import { connectorStatus } from '../lib/connectors';
  import { upsertById } from '../lib/group';
  import WakeTest from './settings/WakeTest.svelte';
  import Permissions from '../lib/components/Permissions.svelte';
  import { t, tk, tn } from '../lib/i18n.svelte';
  import { isLinux, isWindows } from '../lib/platform';
  import DesktopShortcuts from '../lib/components/DesktopShortcuts.svelte';

  const STEPS = [
    // Linux : pas de droits à accorder ; l'étape montre le son et les raccourcis du bureau.
    { id: 'permissions', label: isLinux ? tk('Son et raccourcis') : isWindows ? tk('Micro et son') : tk('Permissions macOS'), icon: 'shield' },
    { id: 'agent', label: tk('Agent IA'), icon: 'agent' },
    { id: 'repos', label: tk('Dépôts'), icon: 'folder' },
    { id: 'connectors', label: tk('Connecteurs'), icon: 'plug' },
    { id: 'wake', label: tk('Mot d’appel'), icon: 'mic' },
    { id: 'correlation', label: tk('Corrélation'), icon: 'link2' },
  ] as const;

  let step = $state(0);
  let settings = $state<Settings | null>(null);
  let agents = $state<AgentInfo[]>([]);
  let testResult = $state<TestAgentResult | null>(null);
  let testing = $state(false);
  let repos = $state<Repo[]>([]);
  let connectors = $state<Connector[]>([]);
  let refreshing = $state(false);
  let wake = $state<WakeCheck | null>(null);
  let wakeTesting = $state(false);
  let saving = $state(false);
  let pane = $state<HTMLElement>();

  /**
   * Shows step `i` and moves the focus to its heading (WCAG 2.4.3): the button pressed may be
   * gone (« Précédent » on the second step) or left below content that just changed.
   */
  async function goTo(i: number) {
    step = i;
    await tick();
    const h = pane?.querySelector<HTMLElement>('h1');
    h?.setAttribute('tabindex', '-1');
    h?.focus();
  }

  // Error from reading the settings: the steps need them, so the pane offers a retry or a skip.
  let loadError = $state<string | null>(null);
  let loading = $state(false);

  async function loadSettings() {
    loading = true;
    try {
      settings = await api.getSettings();
      // Asked here, ticked by default: saving this step registers Sténo to start at login.
      settings.profile.launch_at_login ??= true;
      loadError = null;
    } catch (e) {
      loadError = e instanceof Error ? e.message : String(e);
    } finally {
      loading = false;
    }
  }

  // The three reads are independent: a failing (or slow) agent CLI neither hides the
  // repositories nor holds back the steps.
  onMount(() => {
    loadSettings();
    api.detectAgents().then((a) => (agents = a), toastError);
    api.listRepos().then((r) => (repos = r), toastError);
  });

  async function testAgent() {
    if (!settings) return;
    testing = true;
    testResult = null;
    try {
      testResult = await api.testAgent(settings.agent.provider);
    } catch (e) {
      testResult = { ok: false, message: e instanceof Error ? e.message : String(e), duration_ms: 0 };
    } finally {
      testing = false;
    }
  }
  async function addRepo() {
    try {
      const p = await api.pickFolder();
      if (!p) return;
      const r = await api.addRepo(p);
      // A folder already listed comes back as its existing entry (#479).
      if (!upsertById(repos, r)) toast(t('« {label} » est déjà dans la liste.', { label: r.label }));
    } catch (e) {
      toastError(e);
    }
  }
  async function removeRepo(r: Repo) {
    try {
      await api.removeRepo(r.id);
      repos = repos.filter((x) => x.id !== r.id);
    } catch (e) {
      toastError(e);
    }
  }
  async function refreshConnectors() {
    refreshing = true;
    try {
      connectors = await api.refreshConnectors();
    } catch (e) {
      toastError(e);
    } finally {
      refreshing = false;
    }
  }
  async function setConnector(c: Connector, on: boolean) {
    try {
      Object.assign(c, await api.updateConnector(c.id, on, on));
    } catch (e) {
      toastError(e);
    }
  }

  const checkWake = debounce(async (w: string) => {
    try {
      wake = await api.checkWakeWord(w, settings?.voice.strict ?? false);
    } catch {}
  }, 350);
  $effect(() => {
    if (settings && STEPS[step].id === 'wake') checkWake(settings.voice.wake_word);
  });
  // Detected once, when the step is first shown (the agent CLI runs each time); « Rafraîchir »
  // asks again. Not keyed on an empty list: an agent with no MCP server answers [] (issue #451).
  let connectorsAsked = false;
  $effect(() => {
    if (STEPS[step].id === 'connectors' && !connectorsAsked) {
      connectorsAsked = true;
      refreshConnectors();
    }
  });

  async function persist() {
    if (!settings) return;
    settings = await api.saveSettings($state.snapshot(settings) as Settings);
    setPrefs(settings);
  }

  async function next() {
    saving = true;
    try {
      await persist();
      if (step < STEPS.length - 1) await goTo(step + 1);
      else {
        await api.completeOnboarding();
        toast(t('Sténo est prêt.'));
        navigate('/meetings');
      }
    } catch (e) {
      toastError(e);
    } finally {
      saving = false;
    }
  }

  /** Passer l'assistant : il ne se rouvrira pas (tout reste réglable dans les Réglages). */
  async function skip() {
    try {
      await persist();
      await api.completeOnboarding();
    } catch (e) {
      toastError(e);
    }
    navigate('/meetings');
  }

  async function openWakeTest() {
    try {
      await persist();
      wakeTesting = true;
    } catch (e) {
      toastError(e);
    }
  }

  // Claude Code et Codex toujours proposés ; Antigravity, Grok et les autres s'ils sont
  // détectés (ou déjà choisis). Ordre : agents mis en avant d'abord.
  const ALWAYS = ['claude-code', 'codex'];
  const obAgents = $derived(sortAgents(agents).filter((a) => ALWAYS.includes(a.id) || a.installed || a.id === settings?.agent.provider));

  async function modelsLater(e: MouseEvent) {
    e.preventDefault();
    try {
      await persist();
    } catch {
      // Rien de bloquant : on ouvre quand même les Réglages.
    }
    navigate('/settings?section=agent');
  }

  const blockable = $derived(connectors.filter((c) => c.write_blockable));
  const hiddenCount = $derived(connectors.length - blockable.length);
</script>

<div class="ob">
  <aside class="rail">
    <div class="brand"><span class="btile"><Logo size={40} tile icon={prefs.appIcon} /></span><div><strong>Sténo</strong><p class="tiny">{t('Premier lancement')}</p></div></div>
    <div class="prog" role="progressbar" aria-label={t('Progression')} aria-valuemin={1} aria-valuemax={STEPS.length} aria-valuenow={step + 1}>
      <span style="width: {((step + 1) / STEPS.length) * 100}%"></span>
    </div>
    <ol class="steps">
      {#each STEPS as s, i (s.id)}
        <li class:cur={i === step} class:done={i < step}>
          <button onclick={() => (i <= step ? goTo(i) : null)} disabled={i > step} aria-current={i === step ? 'step' : undefined}>
            <span class="num">{#if i < step}<Icon name="check" size={12} stroke={2} />{:else}{i + 1}{/if}</span>
            {t(s.label)}
          </button>
        </li>
      {/each}
    </ol>
    <p class="tiny note">{t('Tout reste sur cet ordinateur. Vous pourrez tout modifier dans les Réglages.')}</p>
  </aside>

  <main class="pane scroll" bind:this={pane}>
    {#if settings}
      <div class="inner">
        {#key step}<span class="illus" aria-hidden="true"><Icon name={STEPS[step].icon} size={24} stroke={1.6} /></span>{/key}
        <p class="label">{t('Étape {n} sur {total}', { n: step + 1, total: STEPS.length })}</p>

        {#if STEPS[step].id === 'permissions' && isLinux}
          <h1>{t('Son et raccourcis')}</h1>
          <p class="lead">{t('Sténo capte votre micro et le son de l’app de l’appel (Teams, Slack, Zoom…) par le serveur son, sans autorisation à accorder. Il n’écoute que lorsque vous démarrez l’écoute.')}</p>
          <Permissions />
          <DesktopShortcuts shortcuts={settings.audio.shortcuts} />
          <p class="small faint">{t('Vous retrouverez ces informations dans Réglages → Son et raccourcis.')}</p>
        {:else if STEPS[step].id === 'permissions' && isWindows}
          <h1>{t('Micro et son')}</h1>
          <p class="lead">{t('Sténo capte votre micro et le son de l’app de l’appel (Teams, Slack, Zoom…). Windows demande seulement que les applications de bureau aient accès au micro. Il n’écoute que lorsque vous démarrez l’écoute.')}</p>
          <Permissions />
          <p class="small faint">{t('Vous retrouverez ces informations dans Réglages → Micro et son.')}</p>
        {:else if STEPS[step].id === 'permissions'}
          <h1>{t('Permissions macOS')}</h1>
          <p class="lead">{t('Sténo a besoin du micro et de l’audio du système (pour entendre l’app de l’appel : Teams, Slack, Zoom…) ; l’accessibilité lui permet de lire le titre de l’appel. Il n’écoute que lorsque vous démarrez l’écoute.')}</p>
          <Permissions />
          <p class="small faint">{t('Vous retrouverez ces droits dans Réglages → Permissions.')}</p>

        {:else if STEPS[step].id === 'agent'}
          <h1>{t('Agent IA')}</h1>
          <p class="lead">{t('Choisissez le CLI d’agent déjà connecté à votre abonnement. Sténo ne l’appelle que sur demande et en fin de réunion.')}</p>
          <div class="choices" role="radiogroup" aria-label={t('Agent IA')}>
            {#each obAgents as a (a.id)}
              <label class="choice" class:sel={settings.agent.provider === a.id} class:off={!a.installed || !!a.error}>
                <input type="radio" name="ob-agent" value={a.id} bind:group={settings.agent.provider} disabled={!a.installed || !!a.error} />
                <AgentLogo id={a.id} name={a.name} size={20} />
                <span class="grow"><strong>{a.name}</strong> <span class="faint small">{a.error ?? (a.installed ? (a.version ?? t('installé')) : t('non installé'))}</span></span>
                <span class="badge {a.support === 'supported' ? 'ok' : a.support === 'experimental' ? 'warn' : ''}">{a.support === 'supported' ? t('Supporté') : a.support === 'experimental' ? t('Expérimental') : t('Générique')}</span>
              </label>
            {/each}
          </div>
          <DiskReadWarning agent={settings.agent.provider} {agents} />
          <div class="row">
            <button class="btn" onclick={testAgent} disabled={testing}>{testing ? t('Test en cours…') : t('Tester l’agent')}</button>
            <!-- Always in the page, so that the result arriving in it is announced (issue #299). -->
            <span class="small res" class:okc={testResult?.ok} class:errc={testResult && !testResult.ok} role="status">{#if testResult}<Icon name={testResult.ok ? 'check' : 'x'} size={13} stroke={2} />{testResult.message}{/if}</span>
          </div>
          <p class="small faint later"><Icon name="info" size={13} /><span>{t('Modèle et niveau de réflexion se règlent pour les recherches, le compte rendu et les notes.')} <a href="#/settings?section=agent" onclick={modelsLater}>{t('Choisir les modèles plus tard dans Réglages')}</a></span></p>

        {:else if STEPS[step].id === 'repos'}
          <h1>{t('Dépôts lisibles')}</h1>
          <p class="lead">{t('Les dossiers de code que l’agent peut lire (jamais modifier) pour répondre à vos questions.')}</p>
          <ul class="repos">
            {#each repos as r (r.id)}
              <li><Icon name="folder" size={15} /><strong>{r.label}</strong><span class="faint small mono grow ellipsis">{r.path}</span><button class="btn ghost sm icon" onclick={() => removeRepo(r)} aria-label={t('Retirer {label}', { label: r.label })}><Icon name="x" size={13} /></button></li>
            {:else}
              <li class="faint">{t('Aucun dossier pour l’instant (facultatif).')}</li>
            {/each}
          </ul>
          <button class="btn" onclick={addRepo}><Icon name="plus" size={14} />{t('Ajouter un dossier…')}</button>

        {:else if STEPS[step].id === 'connectors'}
          <h1>{t('Connecteurs')}</h1>
          <p class="lead">{t('Serveurs MCP de votre agent (Jira, Datadog…). Seuls ceux dont l’écriture peut être bloquée sont proposés.')}</p>
          <ul class="repos">
            {#each blockable as c (c.id)}
              <li>
                <label class="check toggle grow"><span><Icon name="plug" size={14} /> <strong>{c.name}</strong> <span class="faint small">{connectorStatus(c.status).label}</span></span><input class="switch" type="checkbox" role="switch" checked={c.use_live || c.use_correlation} onchange={(e) => setConnector(c, e.currentTarget.checked)} /></label>
              </li>
            {:else}
              <li class="faint">{refreshing ? t('Détection…') : t('Aucun connecteur activable.')}</li>
            {/each}
          </ul>
          {#if hiddenCount}<p class="faint small">{tn(hiddenCount, '{n} connecteur masqué : l’agent ne sait pas bloquer leurs outils d’écriture.', '{n} connecteurs masqués : l’agent ne sait pas bloquer leurs outils d’écriture.')}</p>{/if}
          <button class="btn" onclick={refreshConnectors} disabled={refreshing}><Icon name="refresh" size={14} />{t('Rafraîchir')}</button>

        {:else if STEPS[step].id === 'wake'}
          <h1>{t('Mot d’appel')}</h1>
          <p class="lead"><Translated text={t('Pendant l’écoute, dites « {word}, cherche… » pour lancer une recherche, et « {word}, arrête l’écoute » pour terminer la réunion. Seul votre micro peut le déclencher.')}>{#snippet word()}<strong>{settings?.voice.wake_word || '…'}</strong>{/snippet}</Translated></p>
          <div class="row">
            <input class="input lg wake" bind:value={settings.voice.wake_word} aria-label={t('Mot d’appel')} />
            <button class="btn" onclick={openWakeTest} disabled={!!wake?.errors.length} aria-describedby="ob-wake-checks"><Icon name="mic" size={14} />{t('Tester…')}</button>
          </div>
          <!-- Recomputed as the user types: announced, and they say why "Tester…" is disabled (issue #299). -->
          <div class="msgs" id="ob-wake-checks" aria-live="polite">
            {#if wake}
              {#each wake.errors as e}<p class="errc small">✕ {stripLeadingIcon(e)}</p>{/each}
              {#each wake.warnings as w}<p class="warnc small">⚠ {stripLeadingIcon(w)}</p>{/each}
              {#if !wake.errors.length && !wake.warnings.length}<p class="okc small">✓ {t('Aucun risque repéré.')}</p>{/if}
            {/if}
          </div>
          <label class="check strict"><input class="switch" type="checkbox" role="switch" bind:checked={settings.voice.strict} /> {t('Mode strict (exiger « OK {w} »)', { w: settings.voice.wake_word })}</label>

        {:else}
          <h1>{t('Corrélation')}</h1>
          <p class="lead">{t('Après le compte rendu, Sténo peut le croiser avec le code et les connecteurs pour repérer les contradictions.')}</p>
          <div class="choices" role="radiogroup" aria-label={t('Mode de corrélation')}>
            {#each [['off', t('Désactivée'), t('Jamais.')], ['on_demand', t('À la demande'), t('Bouton « Corréler » sur chaque compte rendu. Recommandé.')], ['auto', t('Automatique'), t('Après chaque réunion. Consomme davantage de quota.')]] as [v, l, h]}
              <label class="choice" class:sel={settings.correlation.mode === v}>
                <input type="radio" name="ob-corr" value={v} bind:group={settings.correlation.mode} />
                <span class="grow"><strong>{l}</strong><span class="faint small block">{h}</span></span>
              </label>
            {/each}
          </div>
        {/if}
        {#if STEPS[step].id === 'permissions'}
          <label class="check toggle login">
            <span>{t('Ouvrir Sténo à l’ouverture de session')}<span class="faint small block">{isLinux ? t('Sténo démarre dans la barre d’état, sans fenêtre. Il n’écoute que lorsque vous démarrez l’écoute.') : isWindows ? t('Sténo démarre dans la zone de notification, sans fenêtre. Il n’écoute que lorsque vous démarrez l’écoute.') : t('Sténo démarre dans la barre des menus, sans fenêtre. Il n’écoute que lorsque vous démarrez l’écoute.')}</span></span>
            <input class="switch" type="checkbox" role="switch" bind:checked={settings.profile.launch_at_login} />
          </label>
        {/if}

        <div class="nav row">
          {#if step > 0}<button class="btn" onclick={() => goTo(step - 1)}>{t('Précédent')}</button>{/if}
          <span class="grow"></span>
          <button class="btn ghost" onclick={skip}>{t('Passer')}</button>
          <button class="btn primary nextbtn" onclick={next} disabled={saving}>{step === STEPS.length - 1 ? t('Terminer') : t('Suivant')}{#if step < STEPS.length - 1}<Icon name="chevron" size={14} stroke={2} />{/if}</button>
        </div>
      </div>
    {:else if loadError}
      <div class="empty full" role="alert">
        <Icon name="warn" size={28} />
        <h2>{t('Impossible de lire les réglages')}</h2>
        <p class="mono small">{loadError}</p>
        <p>{t('Réessayez, ou passez l’assistant : il ne se rouvrira pas et rien ne sera enregistré. Tout se règle ensuite dans les Réglages.')}</p>
        <div class="row">
          <button class="btn primary" onclick={loadSettings} disabled={loading}>{t('Réessayer')}</button>
          <button class="btn ghost" onclick={skip}>{t('Passer l’assistant')}</button>
        </div>
      </div>
    {/if}
  </main>
</div>

{#if wakeTesting && settings}
  <WakeTest bind:settings onclose={() => (wakeTesting = false)} />
{/if}

<style>
  .ob { display: grid; grid-template-columns: 264px 1fr; height: 100%; background: var(--side-bg); }
  .rail { color: var(--side-text); padding: 32px 18px 22px; display: flex; flex-direction: column; gap: 22px; }
  .brand { display: flex; align-items: center; gap: 12px; padding: 0 6px; }
  .btile { display: grid; border-radius: 10px; box-shadow: 0 0 0 1px rgba(255, 255, 255, 0.08), 0 4px 14px rgba(0, 0, 0, 0.3); }
  .brand strong { font-size: 16px; color: #f3f4f8; }
  .brand p { color: var(--side-text-2); }
  .prog { height: 4px; margin: 0 6px; border-radius: 2px; background: rgba(255, 255, 255, 0.08); overflow: hidden; }
  .prog span { display: block; height: 100%; border-radius: 2px; background: linear-gradient(90deg, var(--side-accent-strong), var(--side-accent)); transition: width 240ms var(--ease); }
  .steps { list-style: none; padding: 0; margin: 0; display: flex; flex-direction: column; gap: 2px; flex: 1; }
  .steps button {
    all: unset;
    display: flex;
    align-items: center;
    gap: 11px;
    width: 100%;
    box-sizing: border-box;
    height: 36px;
    padding: 0 10px;
    border-radius: 9px;
    color: var(--side-text-3);
    font-weight: 500;
    transition: background var(--t-fast) var(--ease), color var(--t-fast) var(--ease);
  }
  .steps button:not(:disabled):hover { background: var(--side-hover); }
  .steps button:focus-visible { outline: 2px solid var(--side-accent); }
  .steps .cur button { background: var(--side-active); color: #fff; box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.04); }
  .steps .done button { color: var(--side-text); }
  .num { width: 22px; height: 22px; border-radius: 50%; display: grid; place-items: center; font-size: 11px; font-weight: 600; box-shadow: inset 0 0 0 1.5px rgba(255, 255, 255, 0.18); flex: none; font-variant-numeric: tabular-nums; transition: background var(--t) var(--ease); }
  .cur .num { background: var(--side-accent-strong); color: var(--side-3); box-shadow: 0 0 0 4px color-mix(in srgb, var(--side-accent-strong) 20%, transparent); }
  .done .num { background: color-mix(in srgb, var(--side-accent-strong) 22%, transparent); color: color-mix(in srgb, var(--side-accent) 40%, var(--side-accent-text)); box-shadow: none; }
  .note { color: var(--side-text-2); padding: 0 6px; line-height: 1.5; }
  .pane { background: var(--surface); margin: 8px 8px 8px 0; border-radius: 12px; box-shadow: var(--content-ring); }
  .inner { max-width: 640px; padding: 64px 56px 48px; display: flex; flex-direction: column; gap: 16px; }
  .illus {
    width: 52px;
    height: 52px;
    border-radius: 15px;
    display: grid;
    place-items: center;
    color: var(--accent-text);
    background: linear-gradient(180deg, var(--accent-soft-2), var(--accent-soft));
    box-shadow: inset 0 0 0 1px var(--accent-line);
    margin-bottom: 4px;
    animation: appear 200ms var(--ease);
  }
  .inner h1 { font-size: 26px; margin-top: -8px; }
  /* Focused by goTo() to read the new step; not a control, so no focus ring. */
  .inner h1:focus { outline: none; }
  .lead { color: var(--text-2); font-size: 14.5px; line-height: 1.6; }
  .repos { list-style: none; margin: 0; padding: 4px 0; border: 1px solid var(--line); border-radius: var(--radius-lg); background: var(--surface); box-shadow: var(--shadow-sm); }
  .repos li { display: flex; align-items: flex-start; gap: 12px; padding: 10px 14px; border-top: 1px solid var(--line); animation: appear var(--t) var(--ease) both; }
  .repos li { align-items: center; }
  .repos li:first-child { border-top: 0; }
  .choices { display: flex; flex-direction: column; gap: 6px; }
  .choice { display: flex; align-items: center; gap: 12px; padding: 12px 14px; border: 1px solid var(--line); border-radius: 10px; transition: border-color var(--t-fast) var(--ease), background var(--t-fast) var(--ease); }
  .choice:hover:not(.off) { border-color: var(--line-strong); }
  .choice.sel { background: var(--accent-soft); border-color: var(--accent-line); box-shadow: 0 0 0 1px var(--accent-line); }
  .choice.off { opacity: 0.55; }
  .block { display: block; margin-top: 2px; }
  .wake { width: 260px; font-weight: 600; }
  .msgs { display: flex; flex-direction: column; gap: 3px; }
  .res { display: inline-flex; align-items: center; gap: 6px; }
  .okc { color: var(--ok); }
  .errc { color: var(--err); }
  .warnc { color: var(--warn); }
  .strict { gap: 10px; }
  .login { gap: 16px; }
  .later { display: flex; align-items: flex-start; gap: 7px; line-height: 1.5; }
  .later :global(.icon) { margin-top: 3px; flex: none; }
  .later a { color: var(--accent-text); font-weight: 500; }
  .inner > :global(.btn) { align-self: flex-start; }
  .nav { margin-top: 20px; padding-top: 18px; border-top: 1px solid var(--line); gap: 8px; }
  .nextbtn { min-width: 112px; gap: 4px; }
  .empty.full { height: 100%; }
  .empty .row { gap: 8px; margin-top: 8px; }
</style>
