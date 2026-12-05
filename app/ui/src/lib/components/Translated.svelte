<script lang="ts">
  // A whole translated sentence with markup inside: each `{name}` marker of `text` is rendered by
  // the snippet of the same name, so translators get one sentence they can reorder.
  //   <Translated text={sentence}>{#snippet slash()}<kbd>/</kbd>{/snippet}</Translated>
  // where `sentence` is the translated « Utilisez {slash} pour chercher. » (French in the key).
  // A marker without a snippet stays as written.
  import type { Snippet } from 'svelte';
  import { splitPlaceholders } from '../i18n.svelte';

  let { text, ...snippets }: { text: string; [name: string]: unknown } = $props();
  const parts = $derived(splitPlaceholders(text));
  const snippet = (name: string) => snippets[name] as Snippet | undefined;
</script>

{#each parts as part, i (i)}{#if typeof part === 'string'}{part}{:else if snippet(part.key)}{@render snippet(part.key)?.()}{:else}{`{${part.key}}`}{/if}{/each}
