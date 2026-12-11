<script lang="ts">
  // Warnings shown next to a chosen agent: one when its file reads Sténo does not limit (D-002),
  // one when it may write files although Sténo asks for read-only (D-008). Which agents these are
  // comes from the core (`capabilities`). They never block.
  import { agentName } from '../agents';
  import { t } from '../i18n.svelte';
  import type { AgentInfo } from '../types';
  import Icon from './Icon.svelte';

  /** `agent`: the chosen agent's id ('' or unknown: nothing is shown). */
  let { agent, agents }: { agent: string | null | undefined; agents: readonly AgentInfo[] } = $props();
  const info = $derived(agents.find((a) => a.id === agent));
  const reads = $derived(!!info?.capabilities.reads_any_file);
  const writes = $derived(!!info?.capabilities.may_write_files);
</script>

<!-- Always in the page, so that the warning appearing in it is announced. -->
<div class="disk-read" aria-live="polite">{#if reads}<p class="small" data-disk-warning={agent}><Icon name="warn" size={13} /><span>{t('{agent} : cet agent peut lire les fichiers de votre ordinateur, y compris les données de Sténo avec vos réunions confidentielles.', { agent: agentName(agent, agents) })}</span></p>{/if}{#if writes}<p class="small" data-write-warning={agent}><Icon name="warn" size={13} /><span>{t('{agent} : cet agent peut écrire des fichiers sur votre ordinateur, et les réglages de lecture seule de Sténo ne l’en empêchent pas.', { agent: agentName(agent, agents) })}</span></p>{/if}</div>

<style>
  /* Empty, it takes no room (nor a gap) in the flex or grid that holds it. */
  .disk-read:empty { position: absolute; }
  p { display: flex; gap: 7px; align-items: flex-start; margin: 0; color: var(--text-2); line-height: 1.5; }
  p + p { margin-top: 4px; }
  p :global(.icon) { margin-top: 3px; flex: none; color: var(--warn); }
</style>
