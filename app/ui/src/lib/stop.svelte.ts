// Stopping the meeting. A stop is immediate, whatever the control. With "Proposer contexte,
// documents et format à l'arrêt" on, the window after the stop (mounted once in `Shell`) then
// offers to write the summary now or later. The core asks for it (`take_stop_prompt`), also when
// the stop came from outside this window (menu bar, island, global shortcut, voice).

import { api, onEvent } from './api';
import { live } from './live.svelte';
import { navigate } from './router.svelte';
import { toastError } from './ui.svelte';

/**
 * The window after a stop: whether it is open, and for which meeting. `closed` counts the times it
 * was closed: the meeting page behind it then reads the context again, which the window may have changed.
 */
export const stopDialog = $state<{ open: boolean; meetingId: string | null; closed: number }>({ open: false, meetingId: null, closed: 0 });

/** Stops listening, then opens the meeting page. */
export async function stopNow(): Promise<void> {
  const id = live.s.meeting?.id;
  await api.stopMeeting();
  if (id) navigate(`/meetings/${id}`);
}

/** Listens to a stopped meeting again, on the user's click, and shows it live. */
export async function resumeStopped(id: string): Promise<void> {
  await api.resumeStoppedMeeting(id);
  navigate('/live');
}

/** Shows the window after a stop when the core waits for it. */
export async function showStopPrompt(): Promise<void> {
  const id = await api.takeStopPrompt();
  if (!id) return;
  navigate(`/meetings/${id}`);
  stopDialog.meetingId = id;
  stopDialog.open = true;
}

/**
 * Listens for stops, and asks once now: a window created by the stop starts after the event.
 * Returns the function that stops listening.
 */
export function initStopPrompt(): () => void {
  const un = onEvent('steno://stop-prompt', () => void showStopPrompt().catch(toastError));
  void showStopPrompt().catch(toastError);
  return un;
}
