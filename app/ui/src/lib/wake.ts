// Détection du mot d'appel côté interface (faux backend et aperçus) : même règle que le cœur,
// en plus simple. Précédé d'un préfixe (« OK Sténo »), le mot d'appel est reconnu n'importe où
// dans la phrase ; seul (hors mode strict), en premier mot. Le verbe qui suit détermine
// l'intention (recherche par défaut).
// The bare wake word as the second word counts only after a short interjection (`OPENERS`, as in
// the core's `wake/mod.rs`); punctuation is dropped here, so a pause is not seen.

import type { Settings, WakeDetect } from './types';
import { t, tk } from './i18n.svelte';

export const fold = (s: string) => s.normalize('NFD').replace(/[̀-ͯ]/g, '').replace(/’/g, "'").toLowerCase();

/** Interjections that may come before the bare wake word, as in the core (`wake/mod.rs`). */
const OPENERS = new Set(['bon', 'alors', 'euh', 'bah', 'ben', 'eh', 'oh', 'ah', 'hum', 'ok', 'okay', 'ouais', 'allez', 'tiens', 'so', 'well', 'um', 'uh', 'right', 'alright', 'yeah', 'hey']);

const words = (s: string) => s.replace(/[^\p{L}\p{N}\s'’-]/gu, ' ').split(/\s+/).filter(Boolean);

export function detectWake(text: string, voice: Settings['voice']): WakeDetect {
  const folded = words(fold(text));
  const wake = new Set([fold(voice.wake_word), ...voice.variants.map(fold)].filter(Boolean));
  const prefixes = voice.prefixes.map(fold);
  let idx = -1;
  for (let i = 0; i < folded.length; i++) {
    if (!wake.has(folded[i])) continue;
    const prefixed = i > 0 && prefixes.includes(folded[i - 1]);
    const opening = i === 0 || (i === 1 && OPENERS.has(folded[0]));
    if (prefixed || (!voice.strict && opening)) idx = i;
  }
  if (idx < 0) return { detected: false, intent: null, query: null };
  const orig = words(text);
  const restText = folded.slice(idx + 1).join(' ');
  // Les verbes les plus longs d'abord : « ajoute une action » avant « ajoute ».
  const verbs = Object.entries(voice.verbs)
    .flatMap(([intent, list]) => (list as string[]).map((v) => ({ intent, v: words(fold(v)).join(' ') })))
    .filter((x) => x.v)
    .sort((a, b) => b.v.length - a.v.length);
  for (const { intent, v } of verbs) {
    if (restText === v || restText.startsWith(v + ' ')) {
      const n = v.split(' ').length;
      return { detected: true, intent, query: orig.slice(idx + 1 + n).join(' ') || null };
    }
  }
  return { detected: true, intent: 'search', query: orig.slice(idx + 1).join(' ') || null };
}

// ---------- Variants left over from a previous wake word (#480) ----------

/** Comparison form of a word, like the core's `normalize`: no case, accents or punctuation. */
const comparable = (s: string) => fold(s).replace(/[^\p{L}\p{N}]+/gu, ' ').trim();

function levenshtein(a: string, b: string): number {
  const x = [...a];
  const y = [...b];
  let prev = Array.from({ length: y.length + 1 }, (_, j) => j);
  for (let i = 1; i <= x.length; i++) {
    const cur = [i];
    for (let j = 1; j <= y.length; j++) {
      cur[j] = Math.min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (x[i - 1] === y[j - 1] ? 0 : 1));
    }
    prev = cur;
  }
  return prev[y.length];
}

/**
 * Variants that belong to the previous wake word rather than the current one: once the wake
 * word changes, they would still trigger commands. A variant is stale when it is closer
 * (edit distance) to `previous` than to `current`, so a hand-added phonetic spelling of the old
 * word is caught however far it is, and a variant written for the new word is kept. Empty while
 * the wake word is unchanged (ignoring case and accents) or empty.
 */
export function staleVariants(variants: string[], previous: string, current: string): string[] {
  const prev = comparable(previous);
  const cur = comparable(current);
  if (!prev || !cur || prev === cur) return [];
  return variants.filter((v) => {
    const c = comparable(v);
    return !!c && levenshtein(c, prev) < levenshtein(c, cur);
  });
}

// ---------- Wake word test (PLAN §6.4) ----------

/**
 * Text the wake word test asks the user to read aloud: words that sound like the default wake
 * word (« Sténo »), none of which should trigger. Shown in the interface language with `t()`.
 */
// One string literal: the translation coverage test only reads the first literal of `tk(…)`.
export const WAKE_TEST_TRAP = tk(
  'Le sténographe a noté le scénario du créneau de jeudi. Stéphane a prêté son stylo au ténor de la chorale. Il faudra rester sur le même tempo et étendre le délai. Tout est noté sur le tableau.',
);

/** Command the wake word test asks the user to say, in the interface language. */
export function wakeTestPhrase(voice: Pick<Settings['voice'], 'wake_word' | 'strict' | 'prefixes'>): string {
  const prefix = voice.strict ? (voice.prefixes[0] ?? 'ok') + ' ' : '';
  return `${prefix}${voice.wake_word}, ${t('cherche quelque chose')}`;
}
