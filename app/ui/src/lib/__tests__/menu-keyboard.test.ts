import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import Menu, { type MenuItem } from '../components/Menu.svelte';

// WAI-ARIA menu button pattern (issue #267): `role="menu"` promises arrow keys, focus inside the
// menu while it is open, and focus back on the button when it closes.
describe('Menu keyboard behaviour', () => {
  let target: HTMLElement;
  let after: HTMLButtonElement;
  let app: ReturnType<typeof mount> | null = null;
  let actions: Record<'md' | 'pdf' | 'copy' | 'share', ReturnType<typeof vi.fn<() => void>>>;

  function render(items?: MenuItem[]) {
    actions = { md: vi.fn<() => void>(), pdf: vi.fn<() => void>(), copy: vi.fn<() => void>(), share: vi.fn<() => void>() };
    const list: MenuItem[] = items ?? [
      { label: 'Exporter en Markdown', action: actions.md },
      { label: 'Exporter en PDF', action: actions.pdf },
      { label: 'Partager', action: actions.share, disabled: true, title: 'Indisponible' },
      { label: 'Copier', action: actions.copy, separatorBefore: true },
    ];
    app = mount(Menu, { target, props: { icon: 'share', title: 'Exporter', items: list } });
    flushSync();
  }
  const trigger = () => target.querySelector<HTMLButtonElement>('button[aria-haspopup]')!;
  const menu = () => target.querySelector<HTMLElement>('[role=menu]');
  const items = () => [...target.querySelectorAll<HTMLButtonElement>('[role=menuitem]')];
  const focused = () => document.activeElement?.textContent?.trim();
  function key(el: Element, k: string, init: KeyboardEventInit = {}) {
    el.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true, ...init }));
    flushSync();
  }
  async function settle() {
    for (let i = 0; i < 3; i++) await tick();
    flushSync();
  }
  async function openWith(how: 'click' | 'ArrowDown' | 'ArrowUp') {
    trigger().focus();
    if (how === 'click') trigger().click();
    else key(trigger(), how);
    flushSync();
    await settle();
    expect(menu()).not.toBeNull();
  }

  beforeEach(() => {
    target = document.createElement('div');
    document.body.appendChild(target);
    // A focusable element after the menu, to tab to.
    after = document.createElement('button');
    after.textContent = 'Suivant';
    document.body.appendChild(after);
  });
  afterEach(() => {
    if (app) unmount(app);
    app = null;
    target.remove();
    after.remove();
  });

  it('links the button and the menu', async () => {
    render();
    expect(trigger().getAttribute('aria-haspopup')).toBe('menu');
    expect(trigger().getAttribute('aria-expanded')).toBe('false');
    await openWith('click');
    expect(trigger().getAttribute('aria-expanded')).toBe('true');
    expect(trigger().id).not.toBe('');
    expect(trigger().getAttribute('aria-controls')).toBe(menu()!.id);
    expect(menu()!.getAttribute('aria-labelledby')).toBe(trigger().id);
  });

  it('focuses the first item on open, the last one with ArrowUp', async () => {
    render();
    await openWith('click');
    expect(focused()).toBe('Exporter en Markdown');
    key(document.activeElement!, 'Escape');
    await openWith('ArrowDown');
    expect(menu()).not.toBeNull();
    expect(focused()).toBe('Exporter en Markdown');
    key(document.activeElement!, 'Escape');
    await openWith('ArrowUp');
    expect(focused()).toBe('Copier');
  });

  it('moves between enabled items with the arrows (wrapping), Home and End', async () => {
    render();
    await openWith('ArrowDown');
    key(document.activeElement!, 'ArrowDown');
    expect(focused()).toBe('Exporter en PDF');
    // The disabled item is skipped.
    key(document.activeElement!, 'ArrowDown');
    expect(focused()).toBe('Copier');
    key(document.activeElement!, 'ArrowDown');
    expect(focused()).toBe('Exporter en Markdown');
    key(document.activeElement!, 'ArrowUp');
    expect(focused()).toBe('Copier');
    key(document.activeElement!, 'Home');
    expect(focused()).toBe('Exporter en Markdown');
    key(document.activeElement!, 'End');
    expect(focused()).toBe('Copier');
  });

  it('keeps a single item in the tab order (roving tabindex)', async () => {
    render();
    await openWith('ArrowDown');
    key(document.activeElement!, 'ArrowDown');
    const tabbable = items().filter((b) => b.tabIndex === 0);
    expect(tabbable.map((b) => b.textContent?.trim())).toEqual(['Exporter en PDF']);
  });

  it('closes on Escape and gives focus back to the button', async () => {
    render();
    await openWith('ArrowDown');
    key(document.activeElement!, 'ArrowDown');
    key(document.activeElement!, 'Escape');
    await settle();
    expect(menu()).toBeNull();
    expect(document.activeElement).toBe(trigger());
  });

  it('gives focus back to the button after choosing an item', async () => {
    render();
    await openWith('ArrowDown');
    key(document.activeElement!, 'ArrowDown');
    (document.activeElement as HTMLButtonElement).click();
    await settle();
    expect(actions.pdf).toHaveBeenCalledOnce();
    expect(menu()).toBeNull();
    expect(document.activeElement).toBe(trigger());
  });

  it('closes when Tab leaves the menu', async () => {
    render();
    await openWith('ArrowDown');
    const item = document.activeElement!;
    key(item, 'Tab');
    // The browser then moves focus out of the menu.
    after.focus();
    await settle();
    expect(menu()).toBeNull();
    expect(trigger().getAttribute('aria-expanded')).toBe('false');
  });

  it('closes when focus moves out of the menu another way', async () => {
    render();
    await openWith('ArrowDown');
    after.focus();
    await settle();
    expect(menu()).toBeNull();
  });
});
