<script lang="ts">
  import SettingsRow from '../../lib/components/SettingsRow.svelte';
  import type { Settings } from '../../lib/types';
  import TagInput from '../../lib/components/TagInput.svelte';
  import { t, tk } from '../../lib/i18n.svelte';
  import { toolBudgetUnenforced } from '../../lib/agents';

  let { settings = $bindable() }: { settings: Settings } = $props();
  const MODES = [
    { id: 'off', label: tk('Désactivée'), hint: tk('Jamais de corrélation.') },
    { id: 'on_demand', label: tk('À la demande'), hint: tk('Bouton « Corréler » sur le compte rendu. Recommandé.') },
    { id: 'auto', label: tk('Automatique'), hint: tk('Lancée juste après chaque compte rendu. Consomme plus de quota.') },
  ];
</script>

<SettingsRow label={t('Mode')} hint={t('Croise le compte rendu avec le code et les connecteurs cochés.')} bodyRole="radiogroup" bodyLabel={t('Mode de corrélation')}>
    {#each MODES as m (m.id)}
      <label class="check opt"><input type="radio" name="corr" value={m.id} bind:group={settings.correlation.mode} /><span><strong>{t(m.label)}</strong> <span class="faint small">— {t(m.hint)}</span></span></label>
    {/each}
</SettingsRow>
<SettingsRow label={t('Budget')} hint={t('Appels d’outils au maximum par corrélation.')} for="budget">
    <input id="budget" class="input num" type="number" min="5" max="200" bind:value={settings.correlation.budget} aria-describedby={toolBudgetUnenforced(settings.agent) ? 'budget-desc budget-hint' : 'budget-desc'} />
    {#if toolBudgetUnenforced(settings.agent)}<p id="budget-hint" class="faint small">{t('Appliqué avec Claude Code seulement')}</p>{/if}
</SettingsRow>
<SettingsRow label={t('Exclusions')} hint={t('Jamais de corrélation si le titre contient l’un de ces mots. Jamais pour une réunion confidentielle.')}>
  <TagInput bind:values={settings.correlation.exclude_words} label={t('Mots d’exclusion')} />
</SettingsRow>

<style>
  .opt { align-items: flex-start; padding: 10px 12px; border: 1px solid var(--line); border-radius: 10px; transition: border-color var(--t-fast) var(--ease), background var(--t-fast) var(--ease); }
  .opt:hover { border-color: var(--line-strong); }
  .opt:has(input:checked) { background: var(--accent-soft); border-color: var(--accent-line); }
  .opt input { margin-top: 2px; }
  /* The row is rendered by SettingsRow. */
  :global(.field-body[role='radiogroup']) { gap: 6px; }
  .num { width: 100px; }
</style>
