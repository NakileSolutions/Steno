import fs from 'node:fs';
import path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { detectWake, fold, staleVariants, WAKE_TEST_TRAP, wakeTestPhrase } from '../wake';
import { setLang, t } from '../i18n.svelte';
import { stopPhrase } from '../listening';
import { defaultSettings } from '../mock-data';
import type { Settings } from '../types';

const voice = (patch: Partial<Settings['voice']> = {}): Settings['voice'] => ({ ...defaultSettings().voice, ...patch });

describe('fold', () => {
  it('retire accents, majuscules et apostrophes typographiques', () => {
    expect(fold('Arrête l’Écoute')).toBe("arrete l'ecoute");
  });
});

describe('detectWake', () => {
  it('détecte une recherche et extrait la requête', () => {
    expect(detectWake('Sténo, cherche les erreurs Datadog sur ms-booking depuis hier.', voice())).toEqual({
      detected: true, intent: 'search', query: 'les erreurs Datadog sur ms-booking depuis hier',
    });
  });

  it('reconnaît l’arrêt de l’écoute, avec ou sans accents ni apostrophe typographique', () => {
    for (const t of ["Sténo, arrête l'écoute.", 'Sténo arrête l’écoute', 'steno, ARRETE L’ECOUTE !', 'Sténo, termine la réunion.', 'Sténo, fin de la réunion']) {
      expect(detectWake(t, voice()).intent, t).toBe('stop');
    }
    expect(detectWake("Sténo, arrête l'écoute.", voice()).query).toBeNull();
  });

  it('préfère le verbe le plus long (« ajoute une action » plutôt qu’une recherche)', () => {
    expect(detectWake('Sténo, ajoute une action relancer Marie', voice())).toEqual({ detected: true, intent: 'note', query: 'relancer Marie' });
  });

  it('accepte le mot d’appel en deuxième position et les variantes', () => {
    expect(detectWake('Ok Sténo, résume', voice()).intent).toBe('recap');
    expect(detectWake('Sténau, note : vérifier le quota', voice()).intent).toBe('note');
  });

  it('ne garde aucune variante de l’ancien nom « Scribe » dans les réglages par défaut', () => {
    expect(detectWake('Skribe, note : vérifier le quota', voice()).detected).toBe(false);
    expect(detectWake('Scrib, cherche APP-1234', voice()).detected).toBe(false);
  });

  it('ignore le mot d’appel au-delà des deux premiers mots et les mots pièges', () => {
    expect(detectWake("Au fait, l'outil Sténo dont tu parlais", voice()).detected).toBe(false);
    expect(detectWake('Le script de migration plante', voice()).detected).toBe(false);
    expect(detectWake("Thomas s'est inscrit à la revue", voice()).detected).toBe(false);
  });

  it('takes the bare wake word as the second word only after an interjection (#232)', () => {
    expect(detectWake("La sténo note tout ce qu'on dit", voice()).detected).toBe(false);
    expect(detectWake('Le sténo cherche les erreurs', voice()).detected).toBe(false);
    expect(detectWake('Bon Sténo cherche les erreurs', voice())).toEqual({ detected: true, intent: 'search', query: 'les erreurs' });
    expect(detectWake('Euh, Sténo, résume', voice()).intent).toBe('recap');
  });

  it('exige un préfixe en mode strict', () => {
    const v = voice({ strict: true });
    expect(detectWake('Sténo, cherche APP-1234', v).detected).toBe(false);
    expect(detectWake('Dis Sténo, cherche APP-1234', v)).toEqual({ detected: true, intent: 'search', query: 'APP-1234' });
  });

  it('sans verbe connu : recherche avec toute la phrase', () => {
    expect(detectWake('Sténo, le runbook de ms-pricing', voice())).toEqual({ detected: true, intent: 'search', query: 'le runbook de ms-pricing' });
    expect(detectWake('Sténo.', voice())).toEqual({ detected: true, intent: 'search', query: null });
  });
});

describe('default voice verbs (#443)', () => {
  afterEach(() => setLang('fr'));
  const repo = path.resolve(__dirname, '../../../../..');

  /** Lists of the core's `default_verbs()` (`settings/voice.rs`), read from its string literals. */
  function coreDefaultVerbs(): Record<string, string[]> {
    const rs = fs.readFileSync(path.join(repo, 'crates/steno-core/src/settings/voice.rs'), 'utf8');
    const start = rs.indexOf('fn default_verbs()');
    expect(start).toBeGreaterThan(-1);
    const body = rs.slice(start, rs.indexOf('\n}\n', start));
    const out: Record<string, string[]> = {};
    for (const m of body.matchAll(/m\.insert\(\s*"(\w+)"\.into\(\),\s*v\(&\[([\s\S]*?)\]\)/g)) {
      out[m[1]] = [...m[2].matchAll(/"([^"\\]*)"/g)].map((x) => x[1]);
    }
    return out;
  }

  it('are the core defaults, French then English', () => {
    const core = coreDefaultVerbs();
    expect(Object.keys(core).sort()).toEqual(['cancel', 'check', 'note', 'recap', 'search', 'stop']);
    expect(core.stop).toContain('stop listening');
    expect(defaultSettings().voice.verbs).toEqual(core);
  });

  it('are the defaults documented in docs/contracts.md §4', () => {
    const md = fs.readFileSync(path.join(repo, 'docs/contracts.md'), 'utf8');
    const m = md.match(/"verbs": (\{[^}]*\})/);
    expect(m).not.toBeNull();
    expect(JSON.parse(m![1].replace(/\/\/.*$/gm, ''))).toEqual(coreDefaultVerbs());
  });

  it('let the English interface show and accept an English stop command', () => {
    setLang('en');
    expect(stopPhrase(voice().wake_word, voice().verbs)).toBe('Sténo, stop listening');
    expect(detectWake('Sténo, stop listening.', voice())).toEqual({ detected: true, intent: 'stop', query: null });
    expect(detectWake('Sténo, end the meeting', voice()).intent).toBe('stop');
    expect(detectWake('Sténo, look up the ms-pricing runbook', voice())).toEqual({ detected: true, intent: 'search', query: 'the ms-pricing runbook' });
    expect(detectWake('Sténo, take a note call the platform team', voice())).toEqual({ detected: true, intent: 'note', query: 'call the platform team' });
  });
});

describe('wake word test', () => {
  afterEach(() => setLang('fr'));

  it('asks for a search command in the interface language', () => {
    setLang('fr');
    expect(wakeTestPhrase(voice())).toBe('Sténo, cherche quelque chose');
    expect(detectWake(wakeTestPhrase(voice()), voice())).toEqual({ detected: true, intent: 'search', query: 'quelque chose' });
    setLang('en');
    expect(wakeTestPhrase(voice())).toBe('Sténo, search for something');
    expect(detectWake(wakeTestPhrase(voice()), voice())).toEqual({ detected: true, intent: 'search', query: 'for something' });
  });

  it('starts with the first prefix in strict mode', () => {
    setLang('en');
    const v = voice({ strict: true, prefixes: ['hey', 'ok'] });
    expect(wakeTestPhrase(v)).toBe('hey Sténo, search for something');
    expect(detectWake(wakeTestPhrase(v), v).detected).toBe(true);
  });

  it('shows a trap text in each language that never triggers', () => {
    for (const lang of ['fr', 'en'] as const) {
      setLang(lang);
      const text = t(WAKE_TEST_TRAP);
      if (lang === 'en') expect(text).not.toBe(WAKE_TEST_TRAP);
      for (const sentence of text.split(/(?<=[.!?])\s+/)) {
        expect(detectWake(sentence, voice()).detected, `${lang}: ${sentence}`).toBe(false);
      }
    }
  });
});

describe('staleVariants', () => {
  const steno = ['stenos', 'esteno', 'stenau', 'Sténot'];

  it('flags the variants of the previous wake word after it changes (#480)', () => {
    expect(staleVariants(steno, 'Sténo', 'Ada')).toEqual(steno);
  });

  it('keeps the variants that resemble the new wake word', () => {
    expect(staleVariants([...steno, 'adda', 'hada'], 'Sténo', 'Ada')).toEqual(steno);
  });

  it('flags a hand-added phonetic variant of the previous word, even far from it', () => {
    expect(staleVariants(['stainaud'], 'Sténo', 'Ada')).toEqual(['stainaud']);
  });

  it('flags nothing while the wake word is unchanged, or only its case or accents changed', () => {
    expect(staleVariants(steno, 'Sténo', 'Sténo')).toEqual([]);
    expect(staleVariants(steno, 'Sténo', 'steno')).toEqual([]);
  });

  it('flags nothing while the new wake word is empty', () => {
    expect(staleVariants(steno, 'Sténo', '  ')).toEqual([]);
  });
});
