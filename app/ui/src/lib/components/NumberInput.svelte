<script lang="ts">
  import { untrack } from 'svelte';
  import type { HTMLInputAttributes } from 'svelte/elements';

  /**
   * Whole-number field that can be emptied while typing (#472). The text is kept here: a
   * number typed in it is written to `value` right away (kept within `min` and `max`), so the
   * change shows as unsaved and ⌘S saves it; an empty or invalid text is not, and leaving the
   * field then brings back the value it had before this edit.
   */
  let {
    value = $bindable(),
    min,
    max,
    ...rest
  }: { value: number | null; min: number; max?: number } & Omit<HTMLInputAttributes, 'value' | 'min' | 'max' | 'type'> = $props();

  const show = (v: number | null) => (v === null ? '' : String(v));
  let text = $state(untrack(() => show(value)));

  /** The number the text stands for, kept within the bounds; `null` when it is not a number. */
  function parse(s: string): number | null {
    if (s.trim() === '') return null;
    const n = Math.round(Number(s));
    if (!Number.isFinite(n)) return null;
    return Math.min(max ?? Infinity, Math.max(min, n));
  }

  // A value changed elsewhere ("Annuler", settings saved elsewhere) replaces the text, unless
  // the text already stands for it (a number being typed).
  $effect(() => {
    const v = value;
    untrack(() => {
      if (parse(text) !== v) text = show(v);
    });
  });

  /** The value before this edit, brought back when the field is left empty. */
  let before: number | null = null;

  function oninput(e: Event & { currentTarget: HTMLInputElement }) {
    before ??= value;
    text = e.currentTarget.value;
    const n = parse(text);
    if (n !== null) value = n;
  }
  function onchange() {
    if (parse(text) === null && before !== null) value = before;
    before = null;
    text = show(value);
  }
</script>

<input {...rest} type="number" {min} {max} step="1" value={text} {oninput} {onchange} />
