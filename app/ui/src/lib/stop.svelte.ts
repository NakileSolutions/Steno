// Stopping the meeting from the main window, whichever control is used (Live screen, sidebar,
// ⌘K palette): with "Proposer contexte, documents et format à l'arrêt" on, the context dialog
// (mounted once in `Shell`) comes first, except for a confidential meeting. Then the meeting
// page opens: report countdown, context and documents within reach.
// Stops from outside this window (tray, island, global shortcut, voice) stay immediate.

import { api } from './api';
import { live } from './live.svelte';
import { navigate } from './router.svelte';

/** Context dialog proposed before stopping: whether it is open, and for which meeting. */
export const stopDialog = $state<{ open: boolean; meetingId: string | null }>({ open: false, meetingId: null });

/** Stop requested from the window: proposes context first if the setting asks for it. */
export async function requestStop(): Promise<void> {
  const m = live.s.meeting;
  if (m && !m.confidential) {
    let ask = false;
    try {
      ask = !!(await api.getSettings()).report?.ask_context_on_stop;
    } catch {
      // Unreadable settings: stop at once.
    }
    if (ask) {
      stopDialog.meetingId = m.id;
      stopDialog.open = true;
      return;
    }
  }
  await stopNow();
}

/** Stops listening, then opens the meeting page. */
export async function stopNow(): Promise<void> {
  const id = live.s.meeting?.id;
  await api.stopMeeting();
  if (id) navigate(`/meetings/${id}`);
}
