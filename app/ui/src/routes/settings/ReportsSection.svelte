<script lang="ts">
  import SettingsRow from '../../lib/components/SettingsRow.svelte';
  import AgentGate from '../../lib/components/AgentGate.svelte';
  // Summaries: default format, automatic writing, window after a stop, custom formats.
  import { onMount } from 'svelte';
  import { api } from '../../lib/api';
  import type { ReportTemplate, Settings } from '../../lib/types';
  import Icon from '../../lib/components/Icon.svelte';
  import { t, tk } from '../../lib/i18n.svelte';
  import { secondsDuration } from '../../lib/format';
  import { toastError } from '../../lib/ui.svelte';
  import { isLinux, isWindows } from '../../lib/platform';

  let { settings = $bindable() }: { settings: Settings } = $props();
  let builtins = $state<ReportTemplate[]>([]);
  // A delay set elsewhere (team settings file, older version) may match no preset: it gets its
  // own option, or the select would be blank and the first change would silently replace it.
  const DELAY_PRESETS: [number, string][] = [[0, tk('Aucun (rédaction immédiate)')], [30, tk('30 secondes')], [60, tk('1 minute')], [120, tk('2 minutes')], [300, tk('5 minutes')]];
  // Value of the first choice: nothing written automatically.
  const MANUAL = -1;
  const choice = $derived(settings.report.auto_summary ? settings.report.context_delay_s : MANUAL);
  function choose(v: number) {
    settings.report.auto_summary = v !== MANUAL;
    if (v !== MANUAL) settings.report.context_delay_s = v;
  }
  const delayOptions = $derived.by(() => {
    const opts = DELAY_PRESETS.map(([v, l]): [number, string] => [v, t(l)]);
    const cur = settings.report.context_delay_s;
    if (!opts.some(([v]) => v === cur)) opts.push([cur, secondsDuration(cur)]);
    return [[MANUAL, t('Ne pas rédiger automatiquement')] as [number, string], ...opts.sort((a, b) => a[0] - b[0])];
  });
  onMount(async () => {
    try {
      builtins = (await api.listReportTemplates()).filter((tp) => tp.builtin);
    } catch {
      builtins = [];
    }
  });

  function add() {
    settings.report.templates.push({ id: '', name: '', instructions: '' });
  }
  // Format déduit d'un compte rendu collé : l'agent propose nom et consignes, à relire.
  let fromExample = $state(false);
  let example = $state('');
  let deducing = $state(false);
  async function deduce() {
    deducing = true;
    try {
      const d = await api.templateFromExample(example);
      settings.report.templates.push({ id: '', name: d.name, instructions: d.instructions });
      fromExample = false;
      example = '';
    } catch (e) {
      toastError(e);
    } finally {
      deducing = false;
    }
  }
  function remove(i: number) {
    const [tp] = settings.report.templates.splice(i, 1);
    if (tp && settings.report.default_template === tp.id) settings.report.default_template = 'standard';
  }
</script>

<p class="intro muted">{t('Le format guide la rédaction : structure, ton, longueur. Il se choisit pour chaque réunion (à l’arrêt de l’écoute ou sur la page de la réunion) ; sinon le format par défaut s’applique.')}</p>

<SettingsRow label={t('Format par défaut')} for="rep-default">
    <select id="rep-default" class="input w" bind:value={settings.report.default_template}>
      <optgroup label={t('Formats prédéfinis')}>
        {#each builtins as tp (tp.id)}<option value={tp.id}>{tp.name}</option>{/each}
      </optgroup>
      {#if settings.report.templates.some((tp) => tp.id)}
        <optgroup label={t('Mes formats')}>
          {#each settings.report.templates.filter((tp) => tp.id) as tp (tp.id)}<option value={tp.id}>{tp.name}</option>{/each}
        </optgroup>
      {/if}
    </select>
    {#if builtins.find((tp) => tp.id === settings.report.default_template)}
      <p class="faint small">{builtins.find((tp) => tp.id === settings.report.default_template)?.description}</p>
    {/if}
</SettingsRow>

<SettingsRow label={t('Délai avant la rédaction')} hint={t('Sans rédaction automatique, vous rédigez le compte rendu quand vous voulez. Avec un délai, il se rédige seul après ce temps laissé pour ajouter contexte et documents.')} for="rep-delay">
    <select id="rep-delay" aria-describedby="rep-delay-desc" class="input w" bind:value={() => choice, choose}>
      {#each delayOptions as [v, l] (v)}<option value={v}>{l}</option>{/each}
    </select>
</SettingsRow>

<SettingsRow label={t('À l’arrêt de l’écoute')} hint={isLinux ? t('Après l’arrêt, une fenêtre propose de compléter puis de rédiger le compte rendu, maintenant ou plus tard ; elle s’ouvre aussi après un arrêt depuis l’icône de la barre d’état, un raccourci ou la voix. Jamais pour une réunion confidentielle.') : isWindows ? t('Après l’arrêt, une fenêtre propose de compléter puis de rédiger le compte rendu, maintenant ou plus tard ; elle s’ouvre aussi après un arrêt depuis l’icône de la zone de notification, un raccourci ou la voix. Jamais pour une réunion confidentielle.') : t('Après l’arrêt, une fenêtre propose de compléter puis de rédiger le compte rendu, maintenant ou plus tard ; elle s’ouvre aussi après un arrêt depuis la barre de menus, l’encoche, un raccourci ou la voix. Jamais pour une réunion confidentielle.')}>
    <label class="check toggle"><span>{t('Proposer contexte, documents et format à l’arrêt')}</span><input class="switch" type="checkbox" role="switch" bind:checked={settings.report.ask_context_on_stop} /></label>
</SettingsRow>

<SettingsRow label={t('Mes formats')} hint={t('Enregistrés sur cet ordinateur, réutilisables pour toutes les réunions.')}>
    {#each settings.report.templates as tp, i (i)}
      <div class="tpl">
        <div class="row">
          <input class="input grow" maxlength="120" bind:value={tp.name} placeholder={t('Nom (ex. Note COMEX)')} aria-label={t('Nom du format')} />
          <button class="btn ghost sm icon" onclick={() => remove(i)} title={t('Supprimer ce format')} aria-label={t('Supprimer le format {name}', { name: tp.name })}><Icon name="trash" size={14} /></button>
        </div>
        <textarea class="input" rows="3" maxlength="4000" bind:value={tp.instructions} placeholder={t('Consignes : structure, sections, ton, longueur… Ex. « Trois puces au plus, ton exécutif, chiffres en gras ».')} aria-label={t('Consignes du format {name}', { name: tp.name })}></textarea>
      </div>
    {/each}
    {#if fromExample}
      <div class="tpl">
        <textarea class="input" rows="6" bind:value={example} placeholder={t('Collez ici un compte rendu dont vous aimez la forme : l’IA en déduit la structure, le ton et la longueur, sans reprendre son contenu.')} aria-label={t('Compte rendu d’exemple')}></textarea>
        <div class="row">
          <button class="btn sm primary" onclick={deduce} disabled={deducing || example.trim().length < 40}>{deducing ? t('Analyse…') : t('Proposer le format')}</button>
          <button class="btn sm ghost" onclick={() => (fromExample = false)} disabled={deducing}>{t('Annuler')}</button>
        </div>
      </div>
    {/if}
    <div class="row">
      <button class="btn sm" onclick={add}><Icon name="plus" size={14} />{t('Nouveau format')}</button>
      {#if !fromExample}
        <AgentGate>
          {#snippet children(off)}
            <button class="btn sm" onclick={() => (fromExample = true)} disabled={off}><Icon name="agent" size={14} />{t('À partir d’un exemple')}</button>
          {/snippet}
        </AgentGate>
      {/if}
    </div>
    <p class="faint small">{t('Une réunion sans format choisi reprend celui de la dernière réunion du même titre (ex. chaque « Daily équipe »), sinon le format par défaut.')}</p>
    <p class="faint small">{t('Prédéfinis : {list}.', { list: builtins.map((tp) => tp.name).join(', ') })}</p>
</SettingsRow>

<style>
  .intro { margin: 20px 0 0; line-height: 1.5; }
  .w { max-width: 320px; }
  .tpl { display: flex; flex-direction: column; gap: 6px; padding: 10px; margin-bottom: 8px; border: 1px solid var(--line); border-radius: 10px; background: var(--surface); }
  .tpl textarea { resize: vertical; font: inherit; line-height: 1.5; }
  .row { gap: 6px; align-items: center; }
</style>
