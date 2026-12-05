<script lang="ts">
  import { t } from '../i18n.svelte';
  import { dismissToast, pauseToast, resumeToast, runToastAction, toasts } from '../ui.svelte';

  /** Focus moving between two buttons of the same toast keeps it held. */
  function focusLeft(e: FocusEvent, id: number): void {
    const el = e.currentTarget as HTMLElement;
    if (!(e.relatedTarget instanceof Node && el.contains(e.relatedTarget))) resumeToast(id, 'focus');
  }
</script>

<!-- Always in the page, so screen readers announce each toast added to it. -->
<div class="toasts" aria-live="polite">
  {#each toasts.list as item (item.id)}
    <div
      class="toast {item.kind}"
      role={item.kind === 'err' ? 'alert' : 'status'}
      onpointerenter={() => pauseToast(item.id, 'hover')}
      onpointerleave={() => resumeToast(item.id, 'hover')}
      onfocusin={() => pauseToast(item.id, 'focus')}
      onfocusout={(e) => focusLeft(e, item.id)}
    >
      <span class="ti" aria-hidden="true"></span><span class="tx">{item.text}</span>
      {#if item.action}
        <button class="act" onclick={() => runToastAction(item.id)}>{item.action.label}</button>
      {/if}
      <button class="x" aria-label={t('Fermer le message')} title={t('Fermer le message')} onclick={() => dismissToast(item.id)}>
        <svg viewBox="0 0 24 24" width="12" height="12" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" /></svg>
      </button>
    </div>
  {/each}
</div>

<style>
  .toasts {
    position: fixed;
    bottom: 20px;
    left: 50%;
    transform: translateX(-50%);
    display: flex;
    flex-direction: column;
    gap: 8px;
    z-index: 100;
    pointer-events: none;
    align-items: center;
  }
  .toast {
    display: flex;
    align-items: center;
    gap: 10px;
    max-width: 460px;
    padding: 9px 8px 9px 12px;
    border-radius: 12px;
    background: rgba(27, 31, 42, 0.94);
    color: #f1f2f6;
    box-shadow: 0 0 0 1px rgba(255, 255, 255, 0.06) inset, 0 10px 30px rgba(0, 0, 0, 0.25), 0 2px 6px rgba(0, 0, 0, 0.15);
    backdrop-filter: blur(12px);
    -webkit-backdrop-filter: blur(12px);
    font-size: 13px;
    font-weight: 500;
    line-height: 1.4;
    animation: up 180ms cubic-bezier(0.2, 0, 0, 1);
    pointer-events: auto;
  }
  .tx { flex: 1; min-width: 0; overflow-wrap: anywhere; }
  .act {
    margin-left: 4px;
    padding: 2px 8px;
    border: none;
    border-radius: 6px;
    background: none;
    color: #8fb4ff;
    font: inherit;
    font-weight: 600;
    cursor: pointer;
  }
  .act:hover { background: rgba(255, 255, 255, 0.08); }
  .act:focus-visible { outline: 2px solid #8fb4ff; outline-offset: 1px; }
  .x {
    flex: none;
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border: none;
    border-radius: 6px;
    background: none;
    color: #c3c7d2;
    cursor: pointer;
  }
  .x:hover { background: rgba(255, 255, 255, 0.08); color: #f1f2f6; }
  .x:focus-visible { outline: 2px solid #8fb4ff; outline-offset: 1px; }
  .ti {
    width: 18px;
    height: 18px;
    flex: none;
    border-radius: 50%;
    background: #4cc38a url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='%231b1f2a' stroke-width='3' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M6 12.5l4 4L18 8'/%3E%3C/svg%3E") center / 11px no-repeat;
  }
  .toast.err .ti {
    background: #ff6369 url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='white' stroke-width='3' stroke-linecap='round'%3E%3Cpath d='M12 6.5v7M12 17.5v.1'/%3E%3C/svg%3E") center / 12px no-repeat;
  }
  @keyframes up { from { opacity: 0; transform: translateY(8px) scale(0.98); } }
</style>
