<script lang="ts">
  import SettingsRow from '../../lib/components/SettingsRow.svelte';
  import { onMount } from 'svelte';
  import { api } from '../../lib/api';
  import { TIER_ROWS, agentName, isFeaturedAgent, retargetTier, sortAgents, toolBudgetUnenforced } from '../../lib/agents';
  import { modelLists } from '../../lib/models.svelte';
  import type { AgentInfo, Settings, SkillStatus, TestAgentResult } from '../../lib/types';
  import { toastError } from '../../lib/ui.svelte';
  import AgentLogo from '../../lib/components/AgentLogo.svelte';
  import DiskReadWarning from '../../lib/components/DiskReadWarning.svelte';
  import Icon from '../../lib/components/Icon.svelte';
  import TierRow from './TierRow.svelte';
  import LocalModelsSection from './LocalModelsSection.svelte';
  import { t, tk } from '../../lib/i18n.svelte';

  let { settings = $bindable() }: { settings: Settings } = $props();
  let agents = $state<AgentInfo[]>([]);
  let detecting = $state(true);
  let testing = $state(false);
  let result = $state<TestAgentResult | null>(null);

  async function detect() {
    detecting = true;
    try {
      agents = await api.detectAgents();
    } catch (e) {
      toastError(e);
    } finally {
      detecting = false;
    }
  }
  onMount(detect);

  // Skill « Sténo » dans les agents de l'utilisateur (hors de l'app).
  let skill = $state<SkillStatus | null>(null);
  let installing = $state(false);
  onMount(async () => {
    try {
      skill = await api.stenoSkillStatus();
    } catch {
      skill = null;
    }
  });
  const skillInstalled = $derived(!!skill && skill.targets.length > 0 && skill.targets.every((x) => x.state === 'current') && skill.mcp.every((m) => m.registered));
  const skillOutdated = $derived(!!skill && (skill.targets.some((x) => x.state === 'outdated') || skill.mcp.some((m) => !!m.stale)));
  async function installSkill() {
    installing = true;
    try {
      skill = await api.installStenoSkill();
    } catch (e) {
      toastError(e);
    } finally {
      installing = false;
    }
  }

  async function test() {
    testing = true;
    result = null;
    try {
      result = await api.testAgent(settings.agent.provider);
    } catch (e) {
      result = { ok: false, message: e instanceof Error ? e.message : String(e), duration_ms: 0 };
    } finally {
      testing = false;
    }
  }

  /** Nouvel agent par défaut : les usages qui le suivent (« Agent par défaut ») sont réajustés. */
  function setProvider(id: string) {
    const old = settings.agent.provider;
    if (id === old) return;
    settings.agent.provider = id;
    result = null;
    const efforts = agents.find((a) => a.id === id)?.efforts ?? [];
    const ids = (agent: string) => (modelLists[agent]?.loaded ? modelLists[agent].models.map((m) => m.id) : null);
    for (const r of TIER_ROWS) {
      const tier = settings.agent.tiers[r.id];
      if (!tier.agent.trim())
        settings.agent.tiers[r.id] = retargetTier(tier, '', { efforts, oldModels: ids(old), newModels: ids(id) });
    }
  }

  const SUPPORT: Record<string, [string, string]> = {
    supported: [tk('Supporté'), 'ok'],
    experimental: [tk('Expérimental'), 'warn'],
    generic: [tk('Générique'), ''],
  };
  const sorted = $derived(sortAgents(agents));
  const featured = $derived(sorted.filter((a) => isFeaturedAgent(a.id)));
  const others = $derived(sorted.filter((a) => !isFeaturedAgent(a.id)));
  /** La commande personnalisée et l'IA locale se choisissent même pas encore prêtes (elles se règlent ci-dessous). */
  const selectable = (a: AgentInfo) => a.installed || a.id === 'custom' || a.id === 'local';
  /** Questions and searches would go to the local AI, which only writes summaries. */
  const localOnly = $derived(
    [settings.agent.tiers.search, settings.agent.tiers.quick].some((x) => (x.agent.trim() || settings.agent.provider) === 'local'),
  );
</script>

{#snippet agentRow(a: AgentInfo)}
  <label class="agent" class:sel={settings.agent.provider === a.id} class:off={!a.installed} data-agent={a.id}>
    <input type="radio" name="agent" value={a.id} checked={settings.agent.provider === a.id} onchange={() => setProvider(a.id)} disabled={!selectable(a)} />
    <AgentLogo id={a.id} name={a.name} size={20} />
    <span class="grow">
      <span class="row nm">
        <strong>{agentName(a.id, agents)}</strong>
        <span
          class="badge {SUPPORT[a.support]?.[1] ?? ''}"
          title={a.capabilities.may_write_files
            ? t('Peut écrire des fichiers sur l’ordinateur : les réglages de lecture seule de Sténo ne l’en empêchent pas')
            : a.support === 'experimental'
              ? t('Pas encore vérifié de bout en bout avec une vraie installation de ce CLI : sa lecture seule n’est pas garantie')
              : undefined}
          >{SUPPORT[a.support] ? t(SUPPORT[a.support][0]) : a.support}</span
        >
        {#if a.installed && a.error}<span class="badge err">{t('Erreur')}</span>{:else if a.installed}<span class="badge outline">{t('Installé')}</span>{:else}<span class="badge outline">{t('Non installé')}</span>{/if}
      </span>
      <span class="faint small">
        {#if a.installed && !a.error}{a.version ? t('Version {v}', { v: a.version }) : t('Installé')}{:else}{a.error ?? t('Non installé')}{/if}
        {#if a.installed && !a.capabilities.tool_deny_list}{' · '}{t('ne sait pas bloquer l’écriture des connecteurs')}{/if}
      </span>
    </span>
  </label>
{/snippet}

<h2 class="group-title first">{t('Agent par défaut')}</h2>
<div class="card-group">
  <p class="lead small faint">{t('CLI officiel utilisé avec votre abonnement, pour tout usage sans réglage particulier. Aucun appel d’API payante.')}</p>
  <div class="agents" role="radiogroup" aria-label={t('Agent par défaut')}>
    {#each featured as a (a.id)}{@render agentRow(a)}{/each}
    {#if others.length}
      <details class="others" open={others.some((a) => a.id === settings.agent.provider)}>
        <summary class="small muted">{t('Autres agents ({n})', { n: others.length })}</summary>
        <div class="agents">{#each others as a (a.id)}{@render agentRow(a)}{/each}</div>
      </details>
    {/if}
    {#if detecting && !agents.length}<p class="faint small">{t('Détection des agents installés…')}</p>{/if}
  </div>
  <DiskReadWarning agent={settings.agent.provider} {agents} />
  <div class="row acts">
    <button class="btn" onclick={test} disabled={testing}><Icon name="check" size={14} />{testing ? t('Test en cours…') : t('Tester l’agent')}</button>
    <button class="btn ghost" onclick={detect} disabled={detecting}><Icon name="refresh" size={14} />{t('Détecter à nouveau')}</button>
  </div>
  {#if result}
    <p class="result small" class:ok={result.ok} role="status">
      <Icon name={result.ok ? 'check' : 'x'} size={13} stroke={2} />{result.message}{#if result.duration_ms}{' '}<span class="faint">({(result.duration_ms / 1000).toFixed(1)} s)</span>{/if}
    </p>
  {/if}
</div>

{#if localOnly}
  <p class="notice small" role="note" data-local-only>
    <Icon name="info" size={13} />{t('Avec l’IA locale comme agent par défaut, Sténo ne rédige que les comptes rendus : questions, recherches, corrélation, vérification des actions, état des projets et préparation des réunions sont indisponibles. Choisissez un agent IA pour « Recherches et corrélation » et « Notes et récapitulatifs » ci-dessous pour les garder.')}
  </p>
{/if}

{#if settings.agent.provider === 'custom'}
  <SettingsRow label={t('Commande')} for="custom-cmd">
    {#snippet hint()}{t('Modèle de commande :')} <code>{'{prompt_file}'}</code> {t("= fichier contenant la demande (sinon envoyée sur l'entrée standard),")} <code>{'{model}'}</code>, <code>{'{effort}'}</code> {t('(niveau de réflexion),')} <code>{'{run_dir}'}</code>. {t('Avec ou sans guillemets.')}{/snippet}
      <input id="custom-cmd" aria-describedby="custom-cmd-desc" class="input mono" bind:value={settings.agent.custom_command} placeholder={'mon-agent --print --input {prompt_file}'} />
  </SettingsRow>
{/if}

<h2 class="group-title">{t('Modèles et réflexion')}</h2>
<div class="tiers" role="group" aria-label={t('Modèles et réflexion')}>
  <p class="help small"><Icon name="info" size={13} />{t('Les recherches consomment le plus : un modèle rapide avec une réflexion moyenne convient souvent en direct. Le compte rendu peut viser plus haut.')}</p>
  {#each TIER_ROWS as r (r.id)}
    <TierRow bind:tier={settings.agent.tiers[r.id]} row={r} provider={settings.agent.provider} {agents} />
  {/each}
</div>

<LocalModelsSection bind:settings />

<SettingsRow label={t('Limites')} bodyClass="grid3">
    <label><span class="small muted">{t('Tâches IA en parallèle')}</span><input class="input" type="number" min="1" max="4" bind:value={settings.agent.max_parallel} /></label>
    <div class="cell">
      <label class="small muted" for="live-budget">{t('Appels d’outils par demande')}</label>
      {#if toolBudgetUnenforced(settings.agent)}<span id="live-budget-hint" class="faint small">{t('Appliqué avec Claude Code seulement')}</span>{/if}
      <input id="live-budget" class="input" type="number" min="1" max="50" bind:value={settings.agent.live_tool_budget} aria-describedby={toolBudgetUnenforced(settings.agent) ? 'live-budget-hint' : undefined} />
    </div>
    <label><span class="small muted">{t('Contexte envoyé (secondes)')}</span><input class="input" type="number" min="10" max="900" step="10" bind:value={settings.agent.live_context_seconds} /></label>
</SettingsRow>

<SettingsRow label={t('Agent de secours si le quota est épuisé')} hint={t('Quand le quota de votre agent est épuisé, le compte rendu, la corrélation, l’état du projet et la vérification des actions partent vers cet agent au lieu d’attendre. Jamais pour une réunion ou un projet confidentiel ; même politique en lecture seule.')} for="quota-backup">
    <select id="quota-backup" aria-describedby="quota-backup-desc" class="input" value={settings.agent.quota_backup ?? ''} onchange={(e) => (settings.agent.quota_backup = e.currentTarget.value)}>
      <option value="">{t('Aucun : attendre le retour du quota')}</option>
      {#each sorted.filter((a) => (a.installed && a.id !== 'custom') || a.id === settings.agent.quota_backup) as a (a.id)}
        <option value={a.id}>{agentName(a.id, agents)}{a.installed ? '' : ` (${t('non installé')})`}</option>
      {/each}
    </select>
    <DiskReadWarning agent={settings.agent.quota_backup} {agents} />
    {#if settings.agent.quota_backup === 'local'}
      <p class="faint small" data-local-backup>{t('L’IA locale ne prend le relais que pour les comptes rendus : la corrélation, l’état du projet et la vérification des actions attendent le retour du quota.')}</p>
    {/if}
</SettingsRow>

<h2 class="group-title">{t('Skills')}</h2>
<SettingsRow label={t('Pendant les recherches')} hint={t('Claude Code : l’agent peut charger vos skills (Jira, Datadog, code…) pour aller droit aux bonnes requêtes. Toujours en lecture seule : un skill qui publie reste bloqué.')}>
    <label class="check toggle"><span>{t('Utiliser mes skills')}</span><input class="switch" type="checkbox" role="switch" bind:checked={settings.agent.use_skills} /></label>
</SettingsRow>

<SettingsRow label={t('Sténo dans votre agent')} hint={t('Donne à votre agent (Claude Code, Codex…) un skill et un accès en lecture seule à vos réunions : « refais le compte rendu d’hier au format client », « quelles sont mes actions ouvertes ? ».')}>
    {#if skill}
      {#if skill.targets.length === 0 && skill.mcp.length === 0 && skill.manual.length === 0}
        <p class="faint small">{t('Aucun agent compatible trouvé (Claude Code, Codex…).')}</p>
      {:else}
        <ul class="skill-list small">
          {#each skill.targets as x (x.path)}
            <li><span class="muted">{x.agents}</span> · <code>{x.path}</code> · {x.state === 'current' ? t('à jour') : x.state === 'outdated' ? t('ancienne version') : t('non installé')}</li>
          {/each}
          {#each skill.mcp as m (m.agent)}
            <li>
              <span class="muted">{t('Serveur MCP « steno » dans {agent}', { agent: m.agent })}</span> · {m.registered ? t('déclaré') : m.stale ? t('déclaré avec une autre commande') : t('non déclaré')}
              {#if m.stale && !m.registered}<p class="warnline small" role="status">{t('Il lance « {old} » au lieu de « {cmd} » : « Mettre à jour » le remplace.', { old: m.stale, cmd: `${skill.cli ?? 'steno'} mcp` })}</p>{/if}
              {#if m.error}<p class="warnline small" role="status">{t('{agent} a répondu : {error}', { agent: m.agent, error: m.error })}</p>{/if}
            </li>
          {/each}
          {#each skill.manual as agent (agent)}
            <li>
              <span class="muted">{t('Serveur MCP « steno » dans {agent}', { agent })}</span> · {t('à ajouter à la main')}
              <p class="faint small">{t('Son CLI ne sait pas encore le déclarer pour Sténo : ajoutez un serveur MCP local qui lance « {cmd} » à sa configuration.', { cmd: `${skill.cli ?? 'steno'} mcp` })}</p>
            </li>
          {/each}
        </ul>
        <div class="row acts">
          <button class="btn sm" onclick={installSkill} disabled={installing || skillInstalled}>
            {installing ? t('Installation…') : skillInstalled ? t('Installé') : skillOutdated ? t('Mettre à jour') : t('Installer')}
          </button>
        </div>
      {/if}
    {:else}
      <p class="faint small">{t('Vérification…')}</p>
    {/if}
</SettingsRow>

<SettingsRow label={t('Clé API')}>
    <label class="check toggle"><span>{t('Autoriser l’utilisation d’une clé API')}</span><input class="switch" type="checkbox" role="switch" bind:checked={settings.agent.allow_api_key} /></label>
    <p class="faint small">{t('Désactivé par défaut : Sténo n’utilise que l’abonnement connecté dans le CLI. Une clé API peut entraîner une facturation.')}</p>
</SettingsRow>

<style>
  .group-title { margin: 28px 0 8px 4px; font-size: var(--fs-meta); font-weight: 600; color: var(--text-2); letter-spacing: 0.01em; }
  .group-title.first { margin-top: 24px; }
  .card-group,
  .tiers {
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-sm);
  }
  .card-group { padding: 14px 16px 16px; display: flex; flex-direction: column; gap: 10px; }
  .lead { line-height: 1.45; }
  .agents { display: flex; flex-direction: column; gap: 6px; }
  .agent { display: flex; align-items: center; gap: 12px; padding: 10px 12px; border: 1px solid var(--line); border-radius: 10px; background: var(--surface); transition: border-color var(--t-fast) var(--ease), background var(--t-fast) var(--ease), box-shadow var(--t-fast) var(--ease); }
  .agent:hover:not(.off) { border-color: var(--line-strong); }
  .agent.sel { background: var(--accent-soft); border-color: var(--accent-line); box-shadow: 0 0 0 1px var(--accent-line); }
  .agent.off { opacity: 0.6; }
  .agent .nm { gap: 8px; flex-wrap: wrap; }
  .agent .faint { display: block; margin-top: 1px; }
  .others { display: flex; flex-direction: column; gap: 6px; }
  .others summary { padding: 4px 2px; cursor: default; width: max-content; }
  .others[open] summary { margin-bottom: 6px; }
  .acts { margin-top: 2px; }
  .result { color: var(--err); display: flex; align-items: center; gap: 6px; }
  .result.ok { color: var(--ok); }
  .help { display: flex; align-items: flex-start; gap: 7px; padding: 12px 16px 2px; color: var(--text-2); line-height: 1.5; }
  .help :global(.icon) { margin-top: 3px; color: var(--accent-text); flex: none; }
  .notice { display: flex; gap: 7px; align-items: flex-start; margin: 10px 4px 0; padding: 10px 12px; border-radius: 10px; background: var(--accent-soft); color: var(--text-2); line-height: 1.5; }
  .notice :global(.icon) { margin-top: 3px; flex: none; color: var(--accent-text); }
  /* The row is rendered by SettingsRow; its body is not scoped here, its contents are. */
  :global(.field-body.grid3) { display: grid; grid-template-columns: repeat(3, 1fr); gap: 12px; align-items: end; }
  :global(.field-body.grid3) > label, :global(.field-body.grid3) > .cell { display: flex; flex-direction: column; gap: 4px; }
  .skill-list { margin: 0 0 6px; padding-left: 18px; line-height: 1.6; }
  .skill-list code { font-size: 0.92em; }
</style>
