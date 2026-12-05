// What a change of screen tells assistive technology: the window title names the view
// (WCAG 2.4.2) and the focus moves to the new view's heading (WCAG 2.4.3).
import { t } from './i18n.svelte';
import type { Route } from './router.svelte';
import { MAIN_SECTIONS, SETTINGS_SECTIONS } from './sections';

/** Window title of a route: `<view> — Sténo`, translated. Unknown sections show the meetings. */
export function documentTitle(route: Route): string {
  const id = route.parts[0];
  const main = MAIN_SECTIONS.find((s) => s.id === id) ?? MAIN_SECTIONS[0];
  let label: string = main.label;
  if (main.id === 'settings') {
    const sub = route.query.section ?? 'agent';
    label = SETTINGS_SECTIONS.find((s) => s.id === sub)?.label ?? label;
  }
  return `${t(label)} — Sténo`;
}

function editable(el: Element | null): boolean {
  return !!el && (el.matches('input, textarea, select') || (el as HTMLElement).isContentEditable);
}

/**
 * Focuses the first `<h1>` of a view that was just shown (the view itself when it has none),
 * made focusable with `tabindex="-1"`. Leaves the focus alone when the view already took it
 * (Search focuses its field) or when it is in a text field.
 */
export function focusView(view: HTMLElement | null | undefined): void {
  if (!view) return;
  const active = document.activeElement;
  if (active && active !== document.body && view.contains(active)) return;
  if (editable(active)) return;
  const target = view.querySelector<HTMLElement>('h1') ?? view;
  if (!target.hasAttribute('tabindex')) target.setAttribute('tabindex', '-1');
  target.focus({ preventScroll: true });
}
