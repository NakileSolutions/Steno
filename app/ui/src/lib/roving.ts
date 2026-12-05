// Keyboard pattern of a WAI-ARIA radio group or tab list, for `use:roving` on the element that
// carries `role="radiogroup"` or `role="tablist"` (issue #296):
// - roving tabindex: only the selected item (`aria-checked` / `aria-selected` = true), or the
//   first enabled one when none is, is in the Tab order; it follows outside changes too;
// - arrow keys move the focus and select (click) the item, wrapping around; Home and End go to
//   the first and last item. A horizontal tab list (the default) leaves Up and Down to the page,
//   a vertical one leaves Left and Right; a radio group takes all four.

const ITEM = '[role=radio], [role=tab]';

const isSelected = (el: Element) => el.getAttribute('aria-checked') === 'true' || el.getAttribute('aria-selected') === 'true';
const isEnabled = (el: HTMLElement) => !(el as HTMLButtonElement).disabled && el.getAttribute('aria-disabled') !== 'true';

export function roving(node: HTMLElement) {
  const items = () => [...node.querySelectorAll<HTMLElement>(ITEM)];

  function sync() {
    const all = items();
    const stop = all.find(isSelected) ?? all.find(isEnabled);
    for (const el of all) el.tabIndex = el === stop ? 0 : -1;
  }

  function keys(): { next: string[]; prev: string[] } {
    if (node.getAttribute('role') !== 'tablist') return { next: ['ArrowRight', 'ArrowDown'], prev: ['ArrowLeft', 'ArrowUp'] };
    return node.getAttribute('aria-orientation') === 'vertical' ? { next: ['ArrowDown'], prev: ['ArrowUp'] } : { next: ['ArrowRight'], prev: ['ArrowLeft'] };
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    const from = (e.target as Element | null)?.closest?.(ITEM);
    const list = items().filter(isEnabled);
    const i = from ? list.indexOf(from as HTMLElement) : -1;
    if (i < 0 || !list.length) return;
    const { next, prev } = keys();
    let j: number;
    if (next.includes(e.key)) j = (i + 1) % list.length;
    else if (prev.includes(e.key)) j = (i - 1 + list.length) % list.length;
    else if (e.key === 'Home') j = 0;
    else if (e.key === 'End') j = list.length - 1;
    else return;
    e.preventDefault();
    const to = list[j];
    to.focus();
    if (!isSelected(to)) to.click();
  }

  sync();
  node.addEventListener('keydown', onkeydown);
  const observer = new MutationObserver(sync);
  observer.observe(node, { subtree: true, childList: true, attributes: true, attributeFilter: ['aria-checked', 'aria-selected', 'disabled', 'aria-disabled'] });
  return {
    destroy() {
      observer.disconnect();
      node.removeEventListener('keydown', onkeydown);
    },
  };
}
