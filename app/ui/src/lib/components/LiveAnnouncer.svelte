<script lang="ts">
  // Tells screen readers when the listening changes without the user touching the window
  // (voice command, shortcut, menu bar, audio failure) and reads out audio errors.
  // Both regions are always in the page and only their text changes: screen readers miss
  // a live region inserted together with its content.
  import { live } from '../live.svelte';
  import { liveAnnouncement, type LiveSnapshot } from '../listening';

  let { micGone = false }: { micGone?: boolean } = $props();

  let message = $state('');
  /** Last state seen; the first one read from the core is where the window opens: not announced. */
  let prev: LiveSnapshot | null = null;
  $effect(() => {
    if (!live.ready) return;
    const next: LiveSnapshot = { state: live.s.state, sidecar: live.s.sidecar, micGone };
    const said = prev ? liveAnnouncement(prev, next) : null;
    prev = next;
    if (said) message = said;
  });
</script>

<div class="sr-only" role="status" aria-live="polite" aria-atomic="true">{message}</div>
<div class="sr-only" role="alert">{live.s.last_error ?? ''}</div>
