// Rows checked in a list (meetings, projects) for an action on several at once. Only rows shown
// count: when the list changes (search, filters), the rows no longer shown leave the selection,
// so that an action never reaches a row the user cannot see.

export type Selection<Id> = {
  /** Checked ids, in the order they were checked. */
  readonly ids: Id[];
  readonly size: number;
  has(id: Id): boolean;
  toggle(id: Id, on: boolean): void;
  /** Checks every row shown (`on`), or none. */
  all(shown: Id[], on: boolean): void;
  clear(): void;
  /** Keeps only the rows still shown. */
  keep(shown: Id[]): void;
};

export function createSelection<Id>(): Selection<Id> {
  let ids = $state<Id[]>([]);
  return {
    get ids() {
      return ids;
    },
    get size() {
      return ids.length;
    },
    has: (id) => ids.includes(id),
    toggle(id, on) {
      if (on && !ids.includes(id)) ids = [...ids, id];
      else if (!on && ids.includes(id)) ids = ids.filter((x) => x !== id);
    },
    all(shown, on) {
      ids = on ? [...shown] : [];
    },
    clear() {
      if (ids.length) ids = [];
    },
    keep(shown) {
      const still = ids.filter((x) => shown.includes(x));
      if (still.length !== ids.length) ids = still;
    },
  };
}

/**
 * Escape clears the selection, unless a window (dialog, palette) is open: Escape is theirs then.
 * Returns whether it did.
 */
export function escapeClears(e: KeyboardEvent, selection: Selection<unknown>): boolean {
  if (e.key !== 'Escape' || e.defaultPrevented || !selection.size || document.querySelector('dialog[open]')) return false;
  selection.clear();
  return true;
}
