// Notifications éphémères et boîtes de dialogue (confirmation, saisie).

import { t } from './i18n.svelte';

/** A button in a toast (for example "Undo"); clicking it also closes the toast. */
export type ToastAction = { label: string; run: () => void };
export type Toast = { id: number; text: string; kind: 'info' | 'ok' | 'err'; action?: ToastAction };
export const toasts = $state<{ list: Toast[] }>({ list: [] });
let tid = 0;

/** Shows a toast and returns its id (for `dismissToast`). */
export function toast(text: string, kind: Toast['kind'] = 'info', opts: { action?: ToastAction; duration?: number } = {}): number {
  const id = ++tid;
  toasts.list.push({ id, text, kind, action: opts.action });
  setTimeout(() => dismissToast(id), opts.duration ?? (kind === 'err' ? 6000 : 3200));
  return id;
}

/** Closes a toast before its delay; does nothing if it is already gone. */
export function dismissToast(id: number): void {
  toasts.list = toasts.list.filter((t) => t.id !== id);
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

export function slug(s: string): string {
  return s.normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'reunion';
}
