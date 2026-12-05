// Keyboard focus after an item is removed from a list (WCAG 2.4.3, issue #305).

import { tick } from 'svelte';

/**
 * Once an item of `list` has been removed from under the keyboard focus, puts the focus back in
 * the list: on the control matching `selector` now at `index` (the item that followed), else on
 * the last one (the item that preceded), else on `fallback` (the list's "add" field or button).
 * Leaves the focus alone if it is still in the page (the user moved on meanwhile, or the item
 * stayed).
 */
export async function refocusAfterRemoval(
  list: HTMLElement | null | undefined,
  selector: string,
  index: number,
  fallback?: HTMLElement | null,
): Promise<void> {
  await tick();
  const active = document.activeElement;
  if (active && active !== document.body && active.isConnected) return;
  const items = list?.isConnected ? list.querySelectorAll<HTMLElement>(selector) : [];
  (items[Math.min(index, items.length - 1)] ?? fallback)?.focus();
}
