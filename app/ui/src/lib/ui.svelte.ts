// Notifications éphémères et boîtes de dialogue (confirmation, saisie).

import { tick } from 'svelte';
import { t } from './i18n.svelte';

/** A button in a toast (for example "Undo"); clicking it also closes the toast. */
export type ToastAction = { label: string; run: () => void };
export type Toast = { id: number; text: string; kind: 'info' | 'ok' | 'err'; action?: ToastAction };
export const toasts = $state<{ list: Toast[] }>({ list: [] });
let tid = 0;

/** Why a toast waits: the pointer is on it, or it holds the keyboard focus. */
export type ToastHold = 'hover' | 'focus';
type ToastTimer = { delay: number | null; timer?: ReturnType<typeof setTimeout>; holds: Set<ToastHold>; onClose?: () => void };
const timers = new Map<number, ToastTimer>();

/** Reading time of an `info` / `ok` toast: at least 4 s, 70 ms per character beyond that. */
function readingTime(text: string): number {
  return Math.max(4000, text.length * 70);
}

/**
 * Shows a toast and returns its id (for `dismissToast`). Errors stay until closed; the other
 * toasts close after `duration` (default: their reading time), counted again from the start
 * once the pointer and the focus have left them (WCAG 2.2.1, issue #268). `onClose` runs once
 * when the toast goes away, unless it is through its action button.
 */
export function toast(
  text: string,
  kind: Toast['kind'] = 'info',
  opts: { action?: ToastAction; duration?: number; onClose?: () => void } = {},
): number {
  const id = ++tid;
  toasts.list.push({ id, text, kind, action: opts.action });
  const entry: ToastTimer = { delay: kind === 'err' ? null : (opts.duration ?? readingTime(text)), holds: new Set(), onClose: opts.onClose };
  timers.set(id, entry);
  arm(id, entry);
  return id;
}

function arm(id: number, entry: ToastTimer): void {
  clearTimeout(entry.timer);
  if (entry.delay !== null && entry.holds.size === 0) entry.timer = setTimeout(() => dismissToast(id), entry.delay);
}

/** Holds a toast open (pointer on it, focus inside); does nothing if it is gone. */
export function pauseToast(id: number, why: ToastHold): void {
  const entry = timers.get(id);
  if (!entry) return;
  entry.holds.add(why);
  clearTimeout(entry.timer);
}

/** Releases a hold; once none is left, the toast's full delay starts again. */
export function resumeToast(id: number, why: ToastHold): void {
  const entry = timers.get(id);
  if (!entry || !entry.holds.delete(why)) return;
  arm(id, entry);
}

function removeToast(id: number): ToastTimer | undefined {
  const entry = timers.get(id);
  if (entry) clearTimeout(entry.timer);
  timers.delete(id);
  toasts.list = toasts.list.filter((t) => t.id !== id);
  return entry;
}

/** Closes a toast (its delay is over, its close button, or the caller); does nothing if it is already gone. */
export function dismissToast(id: number): void {
  removeToast(id)?.onClose?.();
}

/** Runs a toast's action button and closes it, without `onClose`. */
export function runToastAction(id: number): void {
  const action = toasts.list.find((t) => t.id === id)?.action;
  removeToast(id);
  action?.run();
}

export function toastError(e: unknown): void {
  toast(e instanceof Error ? e.message : String(e), 'err');
}

export type DialogReq = {
  title: string;
  message?: string;
  confirm: string;
  danger?: boolean;
  input?: { value: string; placeholder?: string; label?: string };
  /** Texte à retaper pour confirmer (double confirmation). */
  typeToConfirm?: string;
  /** Label of a third choice, apart from the other two (answers `false`). */
  alternative?: string;
  /** `true`: confirmed (or the text typed); `false`: the alternative; `null`: cancelled. */
  resolve: (v: string | boolean | null) => void;
};

export const dialogs = $state<{ current: DialogReq | null }>({ current: null });

export function confirmDialog(o: { title: string; message?: string; confirm?: string; danger?: boolean; typeToConfirm?: string }): Promise<boolean> {
  return new Promise((resolve) => {
    dialogs.current = { confirm: t('Confirmer'), ...o, resolve: (v) => resolve(v === true) };
  });
}

/**
 * Three-way question ("Save" / "Don't save" / "Cancel"): `'confirm'`, `'alternative'`, or `null`
 * when cancelled.
 */
export function choiceDialog(o: { title: string; message?: string; confirm: string; alternative: string }): Promise<'confirm' | 'alternative' | null> {
  return new Promise((resolve) => {
    dialogs.current = { ...o, resolve: (v) => resolve(v === true ? 'confirm' : v === false ? 'alternative' : null) };
  });
}

export function promptDialog(o: { title: string; message?: string; value?: string; placeholder?: string; confirm?: string; label?: string }): Promise<string | null> {
  return new Promise((resolve) => {
    dialogs.current = {
      title: o.title,
      message: o.message,
      confirm: o.confirm ?? t('Enregistrer'),
      input: { value: o.value ?? '', placeholder: o.placeholder, label: o.label },
      resolve: (v) => resolve(typeof v === 'string' ? v : null),
    };
  });
}

/**
 * Once a row of `list` has gone away from under the keyboard focus, puts the focus back in the
 * list (WCAG 2.4.3, issues #291 and #305: an item ticked out of a filtered list, or removed): on the control matching `selector` in the row now at `index`
 * (the one that followed), else in the last row, else on `fallback`. Leaves the focus alone if it
 * is still in the page (the user moved on meanwhile, or the row stayed).
 */
export async function refocusList(
  list: HTMLElement | null | undefined,
  selector: string,
  index: number,
  fallback?: HTMLElement | null,
): Promise<void> {
  await tick();
  const active = document.activeElement;
  if (active && active !== document.body && active.isConnected) return;
  const items = list?.isConnected ? list.querySelectorAll<HTMLElement>(selector) : [];
  (items[Math.min(index, items.length - 1)] ?? fallback)?.focus();
}

/**
 * How a scroll requested from script moves: `'auto'` (a jump) when the system asks to reduce
 * motion, `'smooth'` otherwise. CSS `scroll-behavior` does not override an explicit
 * `behavior: 'smooth'`, so every `scrollTo` / `scrollIntoView` that wants to glide asks here
 * (issue #307). Read at each call: the setting can change during a meeting.
 */
export function scrollBehavior(): ScrollBehavior {
  const reduce = typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;
  return reduce ? 'auto' : 'smooth';
}

export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand('copy');
    ta.remove();
    return ok;
  }
}

export function downloadText(filename: string, text: string, type = 'text/markdown'): void {
  downloadBlob(filename, new Blob([text], { type: `${type};charset=utf-8` }));
}

/** Downloads binary content given in base64 (a `.steno` file outside the app). */
export function downloadBase64(filename: string, base64: string, type = 'application/octet-stream'): void {
  downloadBlob(filename, new Blob([Uint8Array.from(atob(base64), (c) => c.charCodeAt(0))], { type }));
}

function downloadBlob(filename: string, blob: Blob): void {
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

/**
 * Part of an export file name built from `s` (issue #444): lowercase letters and digits of any
 * script joined by `-`. Accents are dropped from Latin and Greek letters only (in other scripts
 * the mark is part of the letter: `й`, `が`); everything else, including the characters that are
 * unsafe in a file name on macOS, Linux or Windows and control characters, becomes `-`. At most
 * 60 characters, so that the full name stays under the 255-byte limit of file systems.
 * `fallback` (in the interface language) is used when nothing is left.
 */
export function slug(s: string, fallback: string = t('réunion')): string {
  return fileWords(s) || fileWords(fallback);
}

function fileWords(s: string): string {
  return Array.from(
    s.normalize('NFD')
      .replace(/([\p{Script=Latin}\p{Script=Greek}])\p{M}+/gu, '$1')
      .normalize('NFC')
      .toLowerCase()
      .replace(/[^\p{L}\p{M}\p{N}]+/gu, '-')
      .replace(/^-+/, ''),
  ).slice(0, 60).join('').replace(/-+$/, '');
}
