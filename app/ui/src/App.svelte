<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { router, navigate } from './lib/router.svelte';
  import { initLive } from './lib/live.svelte';
  import { initCapabilities } from './lib/capabilities.svelte';
  import { hideCurrent, onEvent } from './lib/api';
  import { MAIN_SECTIONS } from './lib/sections';
  import { prefs } from './lib/prefs.svelte';
  import Dialogs from './lib/components/Dialogs.svelte';
  import Toasts from './lib/components/Toasts.svelte';
  import Tray from './routes/Tray.svelte';
  import Island from './routes/Island.svelte';
  import Onboarding from './routes/Onboarding.svelte';
  import Shell from './routes/Shell.svelte';

  const isTray = $derived(router.route.path.startsWith('/tray'));
  /** Island at the top centre of the screen while listening (macOS): its own window. */
  const isIsland = $derived(router.route.path.startsWith('/island'));

  onMount(() => {
    initLive();
    initCapabilities();
    const un = onEvent('steno://navigate', ({ route }) => navigate(route));
    return un;
  });

  $effect(() => {
    document.documentElement.classList.toggle('tray', isTray);
    document.documentElement.classList.toggle('island', isIsland);
  });

  function editable(el: Element | null): boolean {
    if (!el) return false;
    const t = el.tagName;
    return t === 'INPUT' || t === 'TEXTAREA' || t === 'SELECT' || (el as HTMLElement).isContentEditable;
  }

  async function onkeydown(e: KeyboardEvent) {
    // The island has no other screen to go to: only Escape, to leave its field.
    if (isIsland) {
      if (e.key === 'Escape' && editable(document.activeElement)) (document.activeElement as HTMLElement).blur();
      return;
    }
    if (document.querySelector('dialog[open]')) return;
    const mod = e.metaKey || e.ctrlKey;
    if (e.key === '/' && !mod && prefs.slashSearch && !editable(document.activeElement)) {
      e.preventDefault();
      let el = document.querySelector<HTMLInputElement>('[data-search]');
      if (!el && !isTray) {
        navigate('/search');
        await tick();
        el = document.querySelector<HTMLInputElement>('[data-search]');
      }
      el?.focus();
      el?.select();
      return;
    }
    if (e.key === 'Escape') {
      if (editable(document.activeElement)) {
        (document.activeElement as HTMLElement).blur();
      } else if (isTray) {
        hideCurrent();
      }
      return;
    }
    if (mod && !e.shiftKey && !e.altKey && /^[1-9]$/.test(e.key) && Number(e.key) <= MAIN_SECTIONS.length && !isTray) {
      e.preventDefault();
      navigate(MAIN_SECTIONS[Number(e.key) - 1].path);
    }
    if (mod && e.key === ',' && !isTray) {
      e.preventDefault();
      navigate('/settings');
    }
  }
</script>

<svelte:window {onkeydown} />

{#if isIsland}
  <Island />
{:else}
  {#if isTray}
    <Tray />
  {:else if router.route.path.startsWith('/onboarding')}
    <Onboarding />
  {:else}
    <Shell />
  {/if}

  <Dialogs />
  <Toasts />
{/if}
