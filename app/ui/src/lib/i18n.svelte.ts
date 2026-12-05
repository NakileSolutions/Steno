// Traduction de l'interface. Le français est la langue source : chaque texte s'écrit
// `t('Texte en français')`, et sa traduction anglaise se trouve dans `i18n/en/*.ts` (clé = le
// texte français exact). Un texte sans traduction reste en français ; le test
// `i18n.test.ts` vérifie que chaque `t('…')` du code a sa traduction.
//
// Variables : `t('Sténo {v} est disponible', { v: '0.2.0' })` (mêmes `{noms}` dans les deux langues).
// Pluriel : `tn(n, '{n} demande', '{n} demandes')`.
// Markup inside a sentence (`<kbd>`, `<strong>`): translate the whole sentence with `{markers}`
// and render it with `<Translated text={t('…')}>` (`components/Translated.svelte`).

import en from './i18n/en/index';

export type Lang = 'fr' | 'en';
export type LangPref = 'auto' | Lang;

/** Language setting last applied in this webview, read before the settings arrive. */
const LANG_KEY = 'steno.language';

/** Langue du système (navigateur / WebView) : anglais sauf si elle commence par « fr ». */
export function systemLang(): Lang {
  const l = (typeof navigator !== 'undefined' && (navigator.languages?.[0] || navigator.language)) || 'fr';
  return l.toLowerCase().startsWith('fr') ? 'fr' : 'en';
}

export function resolveLang(pref: LangPref | null | undefined): Lang {
  return pref === 'fr' || pref === 'en' ? pref : systemLang();
}

function savedPref(): string | null {
  try {
    return localStorage.getItem(LANG_KEY);
  } catch {
    return null;
  }
}

/**
 * Until the settings arrive (or if `get_settings` fails): the language setting last applied in
 * this webview, else the system language, which is what the default `auto` resolves to.
 */
export const i18n = $state<{ lang: Lang }>({ lang: resolveLang(savedPref() as LangPref | null) });
if (typeof document !== 'undefined') document.documentElement.lang = i18n.lang;

/** Applies the language setting and remembers it for the next start of a window. */
export function setLang(pref: LangPref | null | undefined): void {
  i18n.lang = resolveLang(pref);
  if (typeof document !== 'undefined') document.documentElement.lang = i18n.lang;
  try {
    localStorage.setItem(LANG_KEY, pref === 'fr' || pref === 'en' ? pref : 'auto');
  } catch {
    // Storage unavailable: the next start guesses from the system language.
  }
}

function fill(s: string, vars?: Record<string, string | number>): string {
  return vars ? s.replace(/\{(\w+)\}/g, (m, k: string) => (k in vars ? String(vars[k]) : m)) : s;
}

/** Texte traduit (français = clé et repli). */
export function t(fr: string, vars?: Record<string, string | number>): string {
  const s = i18n.lang === 'en' ? ((en as Record<string, string>)[fr] ?? fr) : fr;
  return fill(s, vars);
}

/** A translated sentence cut on its `{markers}`: text pieces and the markers' names, in order. */
export function splitPlaceholders(s: string): Array<string | { key: string }> {
  return s
    .split(/\{(\w+)\}/)
    .map((part, i) => (i % 2 ? { key: part } : part))
    .filter((part) => part !== '');
}

/**
 * Marque un texte à traduire sans le traduire tout de suite : pour les tables définies au
 * chargement du module (menus, libellés), traduites à l'affichage par `t(label)`. Le test de
 * couverture repère aussi ces clés.
 */
export function tk(fr: string): string {
  return fr;
}

/** Singulier / pluriel (variable `{n}` fournie automatiquement). */
export function tn(n: number, one: string, many: string, vars?: Record<string, string | number>): string {
  return t(n > 1 || (i18n.lang === 'en' && n === 0) ? many : one, { n, ...vars });
}

/**
 * Locale for `Intl` (dates, times, numbers): the first system language (`navigator.languages`)
 * that is in the interface language and names a region, so that a US system gets `en-US` and a
 * Canadian French one `fr-CA` (#445); otherwise `en-GB` / `fr-FR`. A malformed tag is skipped.
 */
export function locale(): string {
  const system = typeof navigator !== 'undefined' ? (navigator.languages ?? [navigator.language]) : [];
  for (const tag of system) {
    try {
      const l = new Intl.Locale(tag);
      if (l.language === i18n.lang && l.region) return l.toString();
    } catch {
      // Not a BCP 47 tag (`en_US`): ignored.
    }
  }
  return i18n.lang === 'en' ? 'en-GB' : 'fr-FR';
}
