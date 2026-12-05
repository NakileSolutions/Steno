// State of the audio helper (sidecar) as the core reports it in `live_state.sidecar`
// (contracts.md §5): a wire token, shown to the user through these labels.

import type { LiveState } from './types';
import { t, tk } from './i18n.svelte';

/** Labels (marked `tk`): translated when shown, with `t(...)`. */
export const SIDECAR_LABEL: Record<LiveState['sidecar'], string> = {
  running: tk('Audio actif'),
  starting: tk('Démarrage de l’audio…'),
  stopped: tk('Audio arrêté'),
  missing: tk('Module audio introuvable : lancez steno doctor'),
  error: tk('Erreur audio : voir Réglages → Son et raccourcis'),
};

/** Readable, translated audio helper state; a state unknown to this UI (newer core) is shown as is. */
export function sidecarLabel(state: string): string {
  return Object.hasOwn(SIDECAR_LABEL, state)
    ? t(SIDECAR_LABEL[state as LiveState['sidecar']])
    : t('Audio : {state}', { state });
}
