// What the agents of the settings can do, as the core says (`agent_capabilities`): with the local
// AI as the main engine, questions, correlation, action checks, project status, format
// suggestions and meeting preparation are unavailable. Screens grey them out from here, never
// from their own reading of the settings. Reloaded whenever the settings are saved or a local
// model download ends (and after a model is deleted).

import { api, onEvent } from './api';
import type { AgentCapabilities } from './types';
import { tk } from './i18n.svelte';

export const capabilities = $state<AgentCapabilities>({ local_only: false, agent_features: true, local_summary: false, confidential_summary: false });

/** Why an agent feature is unavailable (shown in the tooltip of the greyed-out control). */
export const LOCAL_ONLY_REASON = tk(
  'Indisponible avec l’IA locale : elle ne rédige que les comptes rendus. Choisissez un agent IA dans Réglages → Agent pour poser des questions, corréler avec le code ou vérifier les actions.',
);

function apply(c: AgentCapabilities): void {
  capabilities.local_only = c.local_only;
  capabilities.agent_features = c.agent_features;
  capabilities.local_summary = c.local_summary;
  capabilities.confidential_summary = c.confidential_summary;
}

export function refreshCapabilities(): Promise<void> {
  return api.agentCapabilities().then(apply).catch(() => {});
}

let started = false;
export function initCapabilities(): void {
  if (started) return;
  started = true;
  void refreshCapabilities();
  onEvent('steno://settings', () => void refreshCapabilities());
  // A model downloaded (or a download given up) changes whether confidential meetings get a summary.
  onEvent('steno://local-model', (d) => {
    if (d.state !== 'downloading' && d.state !== 'verifying') void refreshCapabilities();
  });
}
