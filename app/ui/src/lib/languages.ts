// Langues parlées proposées (retranscription finale, langue d'un projet). Libellés en français
// (marqués `tk`) : à traduire à l'affichage avec `t(label)`.
import { tk } from './i18n.svelte';

export const SPOKEN_LANGUAGES = [
  ['fr', tk('Français')],
  ['en', tk('Anglais')],
  ['es', tk('Espagnol')],
  ['de', tk('Allemand')],
  ['it', tk('Italien')],
  ['pt', tk('Portugais')],
  ['nl', tk('Néerlandais')],
] as const;

export function languageLabel(code: string | null | undefined): string | null {
  return SPOKEN_LANGUAGES.find(([c]) => c === code)?.[1] ?? null;
}
