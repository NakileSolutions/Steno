// Deleting a transcript sentence, with a few seconds to undo it (issue #457).
//
// The sentence is hidden at once and a toast offers "Undo"; `delete_segment` is only called
// when the delay is over, or straight away when the screen goes (`flush`). The ids stay hidden
// while pending, so a transcript reloaded meanwhile does not show the sentence again.

import { SvelteSet } from 'svelte/reactivity';
import { api } from './api';
import { t } from './i18n.svelte';
import { dismissToast, toast, toastError } from './ui.svelte';

/** Time left to undo a deletion, in milliseconds. */
export const UNDO_DELAY_MS = 6000;

export class SegmentDeletes {
  /** Sentences to leave out of the transcript: pending or deleted. */
  readonly hidden = new SvelteSet<number>();
  #pending = new Map<number, { timer: ReturnType<typeof setTimeout>; toastId: number }>();

  /** Hides the sentence and deletes it when the delay is over, unless undone. */
  remove(id: number): void {
    if (this.hidden.has(id)) return;
    this.hidden.add(id);
    const toastId = toast(t('Phrase supprimée.'), 'info', {
      duration: UNDO_DELAY_MS,
      action: { label: t('Annuler la suppression'), run: () => this.undo(id) },
    });
    const timer = setTimeout(() => void this.#commit(id), UNDO_DELAY_MS);
    this.#pending.set(id, { timer, toastId });
  }

  /** Cancels a pending deletion and shows the sentence again. */
  undo(id: number): void {
    const p = this.#pending.get(id);
    if (!p) return;
    clearTimeout(p.timer);
    this.#pending.delete(id);
    dismissToast(p.toastId);
    this.hidden.delete(id);
  }

  /** Deletes every pending sentence now (the screen is going away). */
  flush(): void {
    for (const id of [...this.#pending.keys()]) void this.#commit(id);
  }

  async #commit(id: number): Promise<void> {
    const p = this.#pending.get(id);
    if (!p) return;
    clearTimeout(p.timer);
    this.#pending.delete(id);
    dismissToast(p.toastId);
    try {
      await api.deleteSegment(id);
    } catch (e) {
      // Not deleted: the sentence comes back rather than vanishing until the next reload.
      this.hidden.delete(id);
      toastError(e);
    }
  }
}
