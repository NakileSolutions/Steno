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
