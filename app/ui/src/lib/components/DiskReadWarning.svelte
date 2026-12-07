<script lang="ts">
  // Warning shown next to a chosen agent whose file reads Sténo does not limit (D-002). Which
  // agents these are comes from the core (`capabilities.reads_any_file`). It never blocks.
  import { agentName } from '../agents';
  import { t } from '../i18n.svelte';
  import type { AgentInfo } from '../types';
  import Icon from './Icon.svelte';

  /** `agent`: the chosen agent's id ('' or unknown: nothing is shown). */
  let { agent, agents }: { agent: string | null | undefined; agents: readonly AgentInfo[] } = $props();
  const shown = $derived(!!agents.find((a) => a.id === agent)?.capabilities.reads_any_file);
</script>

<!-- Always in the page, so that the warning appearing in it is announced. -->
<div class="disk-read" aria-live="polite">{#if shown}<p class="small" data-disk-warning={agent}><Icon name="warn" size={13} /><span>{t('{agent} : cet agent peut lire les fichiers de votre ordinateur, y compris les données de Sténo avec vos réunions confidentielles.', { agent: agentName(agent, agents) })}</span></p>{/if}</div>

<style>
  /* Empty, it takes no room (nor a gap) in the flex or grid that holds it. */
  .disk-read:empty { position: absolute; }
  p { display: flex; gap: 7px; align-items: flex-start; margin: 0; color: var(--text-2); line-height: 1.5; }
  p :global(.icon) { margin-top: 3px; flex: none; color: var(--warn); }
</style>
