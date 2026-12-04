// Réunions récentes (barre latérale), rafraîchies sur `steno://meetings`.
import { api, onEvent } from './api';
import type { MeetingSummary } from './types';

export const recent = $state<{ list: MeetingSummary[] }>({ list: [] });

let started = false;
export function initRecent(): void {
  if (started) return;
  started = true;
  // Meetings held or live only: a planned meeting's date is ahead, so it would come first.
  const load = () => api.listMeetings({ planned: false, limit: 6 }).then((l) => (recent.list = l)).catch(() => {});
  load();
  onEvent('steno://meetings', load);
  onEvent('steno://report', load);
}
