// Toasts stay readable (issue #268, WCAG 2.2.1): errors stay until dismissed, the other
// toasts wait while hovered or focused, and every toast has a close button.
import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { dismissToast, pauseToast, resumeToast, toast, toastError, toasts } from '../ui.svelte';
import Toasts from '../components/Toasts.svelte';

const texts = () => toasts.list.map((x) => x.text);

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  for (const x of [...toasts.list]) dismissToast(x.id);
  vi.useRealTimers();
});

describe('toast timing', () => {
  it('keeps an error until it is dismissed', () => {
    toastError(new Error('Synthetic microphone refusal'));
    const id = toasts.list[0].id;
    vi.advanceTimersByTime(60_000);
    expect(texts()).toEqual(['Synthetic microphone refusal']);
    dismissToast(id);
    expect(toasts.list).toEqual([]);
  });

  it('closes a short info toast after at least four seconds', () => {
    toast('Saved.', 'ok');
    vi.advanceTimersByTime(3_900);
    expect(texts()).toEqual(['Saved.']);
    vi.advanceTimersByTime(200);
    expect(toasts.list).toEqual([]);
  });

  it('gives a long message more time', () => {
    const long = 'A synthetic sentence that is long enough to need more reading time. '.repeat(2);
    toast(long);
    vi.advanceTimersByTime(long.length * 70 - 100);
    expect(texts()).toEqual([long]);
    vi.advanceTimersByTime(200);
    expect(toasts.list).toEqual([]);
  });

  it('waits while the toast is hovered or focused, then starts its delay again', () => {
    const id = toast('Saved.', 'ok');
    vi.advanceTimersByTime(3_000);
    pauseToast(id, 'hover');
    pauseToast(id, 'focus');
    vi.advanceTimersByTime(60_000);
    resumeToast(id, 'hover');
    vi.advanceTimersByTime(60_000);
    expect(texts()).toEqual(['Saved.']);
    resumeToast(id, 'focus');
    vi.advanceTimersByTime(3_900);
    expect(texts()).toEqual(['Saved.']);
    vi.advanceTimersByTime(200);
    expect(toasts.list).toEqual([]);
  });

  it('calls onClose when the delay is over or the toast is closed, not after its action', () => {
    const onClose = vi.fn();
    toast('First', 'info', { duration: 1_000, onClose });
    vi.advanceTimersByTime(1_000);
    expect(onClose).toHaveBeenCalledTimes(1);

    const second = toast('Second', 'info', { duration: 1_000, onClose });
    dismissToast(second);
    dismissToast(second);
    expect(onClose).toHaveBeenCalledTimes(2);
  });
});

describe('Toasts component', () => {
  let bar: HTMLElement;
  let shown: ReturnType<typeof mount>;

  beforeEach(() => {
    bar = document.createElement('div');
    document.body.appendChild(bar);
    shown = mount(Toasts, { target: bar });
  });
  afterEach(async () => {
    await unmount(shown);
    bar.remove();
  });

  const toastEl = () => bar.querySelector<HTMLElement>('.toast')!;

  it('keeps the live region in place and offers a named close button', () => {
    expect(bar.querySelector('[aria-live="polite"]')).not.toBeNull();
    toastError(new Error('Synthetic failure'));
    flushSync();
    const close = bar.querySelector<HTMLButtonElement>('button[aria-label="Fermer le message"]');
    expect(close).not.toBeNull();
    close!.click();
    flushSync();
    expect(toasts.list).toEqual([]);
    expect(bar.querySelector('.toast')).toBeNull();
  });

  it('does not close a toast while the pointer is on it', () => {
    toast('Saved.', 'ok');
    flushSync();
    toastEl().dispatchEvent(new Event('pointerenter'));
    vi.advanceTimersByTime(30_000);
    expect(texts()).toEqual(['Saved.']);
    toastEl().dispatchEvent(new Event('pointerleave'));
    vi.advanceTimersByTime(4_100);
    expect(toasts.list).toEqual([]);
  });

  it('does not close a toast while it holds the keyboard focus', () => {
    const run = vi.fn();
    toast('Phrase supprimée.', 'info', { duration: 6_000, action: { label: 'Annuler', run } });
    flushSync();
    const [action, close] = [...toastEl().querySelectorAll('button')];
    action.focus();
    vi.advanceTimersByTime(30_000);
    close.focus();
    vi.advanceTimersByTime(30_000);
    expect(texts()).toEqual(['Phrase supprimée.']);
    close.blur();
    vi.advanceTimersByTime(6_100);
    expect(toasts.list).toEqual([]);
    expect(run).not.toHaveBeenCalled();
  });

  it('runs the action and closes the toast without calling onClose', () => {
    const run = vi.fn();
    const onClose = vi.fn();
    toast('Phrase supprimée.', 'info', { action: { label: 'Annuler', run }, onClose });
    flushSync();
    toastEl().querySelector('button')!.click();
    flushSync();
    expect(run).toHaveBeenCalledTimes(1);
    expect(onClose).not.toHaveBeenCalled();
    expect(toasts.list).toEqual([]);
  });
});
