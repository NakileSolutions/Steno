// Langues parlées proposées (retranscription finale, langue d'un projet). Libellés en français
// (marqués `tk`) : à traduire à l'affichage avec `t(label)`.
import { locale, t, tk } from './i18n.svelte';

export const SPOKEN_LANGUAGES = [
  ['fr', tk('Français')],
  ['en', tk('Anglais')],
  ['es', tk('Espagnol')],
  ['de', tk('Allemand')],
  ['it', tk('Italien')],
  ['pt', tk('Portugais')],
  ['nl', tk('Néerlandais')],
] as const;

/**
 * Languages the Linux and Windows end-of-meeting model (Canary 180M Flash) transcribes; the macOS
 * one takes every language of the list.
 */
export const LINUX_TRANSCRIPTION_LANGUAGES: readonly string[] = ['fr', 'en', 'es', 'de'];

/**
 * The spoken languages the end-of-meeting re-transcription offers on this platform. `limited`:
 * the system uses Canary 180M Flash (Linux, Windows).
 */
export function transcriptionLanguages(limited: boolean) {
  return limited ? SPOKEN_LANGUAGES.filter(([c]) => LINUX_TRANSCRIPTION_LANGUAGES.includes(c)) : [...SPOKEN_LANGUAGES];
}

/**
 * `code` is a spoken language that the end-of-meeting re-transcription cannot use on this
 * platform (`limited`, as for `transcriptionLanguages`): the meeting then keeps its live
 * transcript. `auto`, `off` and no value are fine.
 */
export function cannotRetranscribe(code: string | null | undefined, limited: boolean): boolean {
  return limited && !!code && code !== 'auto' && code !== 'off' && !LINUX_TRANSCRIPTION_LANGUAGES.includes(code);
}

/**
 * Display name of a spoken language, in the interface language: the list's label when it offers
 * the language, otherwise the browser's name for the code (`Intl.DisplayNames`), or the code itself.
 */
export function languageName(code: string): string {
  const label = SPOKEN_LANGUAGES.find(([c]) => c === code)?.[1];
  if (label) return t(label);
  try {
    const name = new Intl.DisplayNames([locale()], { type: 'language', fallback: 'code' }).of(code) ?? code;
    return name.charAt(0).toLocaleUpperCase(locale()) + name.slice(1);
  } catch {
    return code;
  }
}

/**
 * The saved value when `options` does not offer it, else `null`. The core accepts more languages
 * than the list (settings import, project template): the select shows that value as an extra
 * option instead of an empty selection (issue #441).
 */
export function unlistedLanguage(value: string | null | undefined, options: readonly (readonly [string, string])[]): string | null {
  return value && !options.some(([c]) => c === value) ? value : null;
}
