<script lang="ts">
  // Menu déroulant simple (bouton + liste d'actions), fermé au clic extérieur ou sur Échap.
  // Keyboard: WAI-ARIA menu button pattern (arrows, Home/End, Escape and Tab close).
  import { tick, type Snippet } from 'svelte';
  import Icon from './Icon.svelte';

  export type MenuItem = {
    label: string;
    icon?: string;
    hint?: string;
    action: () => void | Promise<void>;
    separatorBefore?: boolean;
    /** Shown but not available; `title` says why. */
    disabled?: boolean;
    title?: string;
  };

  let { label, icon, items, title, children }: { label?: string; icon?: string; items: MenuItem[]; title?: string; children?: Snippet } = $props();

  let open = $state(false);
  let root: HTMLElement | undefined = $state();
  let trigger: HTMLButtonElement | undefined = $state();
  let list: HTMLElement | undefined = $state();
  /** Index of the item that holds `tabindex="0"` (roving tabindex). */
  let active = $state(0);
  const triggerId = $props.id();
  const menuId = `${triggerId}-menu`;

  // WAI-ARIA menu button pattern: focus goes into the menu when it opens, arrows move between the
  // enabled items, and focus comes back to the button when the menu closes with Escape or a choice.
  const enabled = () => items.flatMap((it, i) => (it.disabled ? [] : [i]));

  function focusItem(index: number) {
    active = index;
    list?.querySelectorAll<HTMLElement>('[role="menuitem"]')[index]?.focus();
  }
  async function openMenu(at: 'first' | 'last') {
    const choices = enabled();
    active = (at === 'first' ? choices[0] : choices[choices.length - 1]) ?? 0;
    open = true;
    await tick();
    focusItem(active);
  }
  function close(refocus: boolean) {
    // Focus the button before the focused item leaves the DOM, so focus never falls to <body>.
    if (refocus) trigger?.focus();
    open = false;
  }

  function onwindowclick(e: MouseEvent) {
    if (open && root && !root.contains(e.target as Node)) open = false;
  }
  function ontriggerclick() {
    if (open) close(false);
    else void openMenu('first');
  }
  function ontriggerkeydown(e: KeyboardEvent) {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      void openMenu(e.key === 'ArrowDown' ? 'first' : 'last');
    }
  }
  function onmenukeydown(e: KeyboardEvent) {
    const choices = enabled();
    const pos = choices.indexOf(active);
    let next: number | undefined;
    if (e.key === 'ArrowDown') next = choices[(pos + 1) % choices.length];
    else if (e.key === 'ArrowUp') next = choices[(pos - 1 + choices.length) % choices.length];
    else if (e.key === 'Home') next = choices[0];
    else if (e.key === 'End') next = choices[choices.length - 1];
    else if (e.key === 'Tab') {
      // Let the browser move focus on, out of the menu.
      close(false);
      return;
    } else return;
    e.preventDefault();
    if (next !== undefined) focusItem(next);
  }
  function onkeydown(e: KeyboardEvent) {
    if (open && e.key === 'Escape') {
      e.stopPropagation();
      close(true);
    }
  }
  function onfocusout(e: FocusEvent) {
    // Focus left the menu (Tab, a click elsewhere that takes focus…). A null `relatedTarget` is
    // left to the outside-click handler: WebKit does not focus a clicked button.
    const to = e.relatedTarget as Node | null;
    if (open && to && root && !root.contains(to)) open = false;
  }
  async function run(it: MenuItem) {
    if (it.disabled) return;
    close(true);
    await it.action();
  }
</script>

<svelte:window onclick={onwindowclick} />

<div class="menu" bind:this={root} {onkeydown} {onfocusout} role="presentation">
  <button
    bind:this={trigger}
    id={triggerId}
    class="btn sm ghost"
    class:icon={!label}
    onclick={ontriggerclick}
    onkeydown={ontriggerkeydown}
    aria-haspopup="menu"
    aria-expanded={open}
    aria-controls={open ? menuId : undefined}
    {title}
    aria-label={title ?? label}
  >
    {#if icon}<Icon name={icon} size={15} />{/if}{#if label}{label}<Icon name="chevron" size={12} stroke={2} />{/if}{@render children?.()}
  </button>
  {#if open}
    <ul class="pop" role="menu" id={menuId} aria-labelledby={triggerId} bind:this={list} onkeydown={onmenukeydown}>
      {#each items as it, i (it.label)}
        {#if it.separatorBefore}<li class="sep" role="separator"></li>{/if}
        <li role="none">
          <button role="menuitem" tabindex={i === active ? 0 : -1} onclick={() => run(it)} onfocus={() => (active = i)} disabled={it.disabled} title={it.title}>
            {#if it.icon}<Icon name={it.icon} size={14} />{/if}
            <span class="grow">{it.label}</span>
            {#if it.hint}<span class="hint">{it.hint}</span>{/if}
          </button>
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .menu { position: relative; display: inline-block; }
  .pop {
    position: absolute;
    right: 0;
    top: calc(100% + 4px);
    z-index: 20;
    min-width: 250px;
    list-style: none;
    margin: 0;
    padding: 4px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--surface);
    box-shadow: var(--shadow-md, 0 8px 24px rgba(0, 0, 0, 0.16));
    animation: appear 120ms var(--ease);
  }
  .pop button {
    all: unset;
    box-sizing: border-box;
    display: flex;
    align-items: center;
    gap: 9px;
    width: 100%;
    padding: 7px 10px;
    border-radius: 7px;
    font-size: var(--fs-ui);
    color: var(--text);
    cursor: pointer;
  }
  .pop button:hover, .pop button:focus-visible { background: var(--accent-soft); }
  .pop button:disabled { opacity: 0.5; cursor: default; background: none; }
  /* `all: unset` above also resets the outline; restore the keyboard focus ring (WCAG 2.4.7). */
  .pop button:focus-visible { outline: 2px solid var(--focus); outline-offset: -2px; }
  .hint { color: var(--text-3); font-size: var(--fs-micro); }
  .sep { height: 1px; margin: 4px 6px; background: var(--line); }
</style>
