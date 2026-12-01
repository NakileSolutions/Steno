<script lang="ts">
  // Greys out an agent feature (question, correlation, action check…) when the local AI is the
  // main engine (`capabilities.agent_features` is false, as the core says). The control is
  // rendered disabled inside a focusable wrapper: a disabled button gets neither hover nor focus,
  // so the wrapper shows the reason on hover and on keyboard focus, and screen readers read it
  // through `aria-describedby`. Escape hides it.
  import type { Snippet } from 'svelte';
  import { capabilities, LOCAL_ONLY_REASON } from '../capabilities.svelte';
  import { t } from '../i18n.svelte';

  let {
    children,
    align = 'center',
    block = false,
  }: {
    /** Renders the control; its argument tells whether it must be disabled. */
    children: Snippet<[boolean]>;
    /** Side the tooltip is aligned on (narrow windows: `start` or `end`). */
    align?: 'start' | 'center' | 'end';
    /** The wrapper takes the full width (a form row). */
    block?: boolean;
  } = $props();

  const uid = `gate-${Math.random().toString(36).slice(2, 10)}`;
  const off = $derived(!capabilities.agent_features);
  let hidden = $state(false);
</script>

{#if off}
  <!-- Focusable on purpose: the disabled control cannot take focus, and keyboard users must reach
       the reason too. Escape only hides the tooltip. -->
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
  <span
    class="gate {align}"
    class:block
    class:hidden
    tabindex="0"
    role="group"
    aria-describedby={uid}
    data-unavailable="local-ai"
    onkeydown={(e) => {
      if (e.key === 'Escape') hidden = true;
    }}
    onfocus={() => (hidden = false)}
    onmouseenter={() => (hidden = false)}
  >
    {@render children(true)}
    <span class="tip" role="tooltip" id={uid}>{t(LOCAL_ONLY_REASON)}</span>
  </span>
{:else}
  {@render children(false)}
{/if}

<style>
  .gate { position: relative; display: inline-flex; border-radius: var(--r-sm, 6px); }
  .gate.block { display: flex; width: 100%; }
  .gate:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
  /* Hover reaches the wrapper, not the disabled control. */
  .gate :global(:disabled) { pointer-events: none; }
  .tip {
    display: none;
    position: absolute;
    bottom: calc(100% + 6px);
    z-index: 50;
    width: max-content;
    max-width: min(300px, 80vw);
    padding: 7px 10px;
    border-radius: 8px;
    background: var(--text);
    color: var(--bg, #fff);
    font-size: var(--fs-micro, 12px);
    font-weight: 400;
    line-height: 1.45;
    white-space: normal;
    text-align: left;
    box-shadow: var(--shadow-sm);
    pointer-events: none;
  }
  .center .tip { left: 50%; transform: translateX(-50%); }
  .start .tip { left: 0; }
  .end .tip { right: 0; }
  .gate:hover:not(.hidden) .tip,
  .gate:focus-within:not(.hidden) .tip { display: block; }
</style>
