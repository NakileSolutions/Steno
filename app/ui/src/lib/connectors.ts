// Connector states as the core sends them (`Connector.status`, contracts.md §5): a token, shown
// to the user through `connectorStatus` only, in Settings and in the first-launch assistant.

import { t, tk } from './i18n.svelte';

const STATUS: Record<string, { label: string; hint?: string }> = {
  connected: { label: tk('Connecté') },
  needs_auth: { label: tk('Connexion requise'), hint: tk('Connectez-vous à ce connecteur dans votre agent.') },
  pending: { label: tk('Connexion en cours') },
  failed: { label: tk('En échec') },
  configured: { label: tk('Configuré') },
  absent: { label: tk('Introuvable'), hint: tk('L’agent ne déclare plus ce connecteur.') },
  unknown: { label: tk('Inconnu') },
};

/** Translated label and hint of a connector state; a token this version does not know keeps a
 * generic label with the token itself. `ok`: the connector answered (green dot). */
export function connectorStatus(status: string | null | undefined): { label: string; hint: string; ok: boolean } {
  const s = status?.trim() ?? '';
  const known = Object.hasOwn(STATUS, s.toLowerCase()) ? STATUS[s.toLowerCase()] : undefined;
  if (!known) return { label: s ? t('Inconnu ({status})', { status: s }) : t('Inconnu'), hint: '', ok: false };
  return { label: t(known.label), hint: known.hint ? t(known.hint) : '', ok: known === STATUS.connected };
}
