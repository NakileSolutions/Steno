<script lang="ts">
  // A Settings row: a title and its hint on the left, the controls on the right (issue #300).
  // Screen readers get the title and the hint with the controls (WCAG 1.3.1, 3.3.2):
  // - with `for`, the title labels that field, and the hint, outside the label so that it does
  //   not become part of the field's name, has the id `{for}-desc` for the field's
  //   `aria-describedby`;
  // - otherwise the controls form a group named by the title and described by the hint.
  import type { Snippet } from 'svelte';

  let {
    label,
    hint,
    for: forId,
    class: cls = '',
    bodyClass = '',
    bodyRole = 'group',
    bodyLabel,
    children,
  }: {
    label: string;
    hint?: string | Snippet;
    for?: string;
    class?: string;
    bodyClass?: string;
    /** Role of the controls' container, without `for` (a set of radio buttons is a `radiogroup`). */
    bodyRole?: 'group' | 'radiogroup';
    /** Name of the controls' container when the title alone is too short (otherwise the title). */
    bodyLabel?: string;
    children: Snippet;
  } = $props();

  const uid = $props.id();
  const hintId = $derived(forId ? `${forId}-desc` : `${uid}-hint`);
</script>

<div class="field {cls}">
  <div class="field-label">
    {#if forId}<label for={forId}>{label}</label>{:else}<span id="{uid}-label">{label}</span>{/if}
    {#if hint}<span class="hint" id={hintId}>{#if typeof hint === 'string'}{hint}{:else}{@render hint()}{/if}</span>{/if}
  </div>
  {#if forId}
    <div class="field-body {bodyClass}">{@render children()}</div>
  {:else}
    <div
      class="field-body {bodyClass}"
      role={bodyRole}
      aria-label={bodyLabel}
      aria-labelledby={bodyLabel ? undefined : `${uid}-label`}
      aria-describedby={hint ? hintId : undefined}
    >
      {@render children()}
    </div>
  {/if}
</div>
