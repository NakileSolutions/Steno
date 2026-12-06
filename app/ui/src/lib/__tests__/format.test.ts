import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  calendarDate, cap, cleanSnippet, clockDuration, shortDuration, stripLeadingIcon, dayLabel, debounce, duration, fullDate, highlight, INTENT_LABEL, isoDate,
  offset, relDay, shortDate, STATUS_LABEL, time, timeS, upcomingDay,
} from '../format';
import { locale, setLang } from '../i18n.svelte';

// Jeudi 26 novembre 2026, 15:00 à Paris (TZ fixé dans vitest.config.ts).
const NOW = new Date('2026-11-26T15:00:00+01:00');

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
});
afterEach(() => vi.useRealTimers());

describe('dates', () => {
  it('formate heures et dates en français', () => {
    expect(time('2026-11-26T10:30:06+01:00')).toBe('10:30');
    expect(timeS('2026-11-26T10:30:06+01:00')).toBe('10:30:06');
    expect(shortDate('2026-11-26T10:30:06+01:00')).toBe('26 nov.');
    expect(fullDate('2026-11-26T10:30:06+01:00')).toBe('Jeudi 26 novembre 2026');
  });

  it('rend telles quelles les valeurs qui ne sont pas des dates', () => {
    expect(time('vendredi')).toBe('vendredi');
    expect(timeS('fin de semaine')).toBe('fin de semaine');
    expect(shortDate('vendredi')).toBe('vendredi');
    expect(fullDate('vendredi')).toBe('Vendredi');
    expect(dayLabel('vendredi')).toBe('vendredi');
    expect(relDay('la semaine prochaine')).toBe('la semaine prochaine');
  });

  it('accepte les valeurs vides', () => {
    expect(time(null)).toBe('');
    expect(time(undefined)).toBe('');
    expect(timeS('')).toBe('');
  });

  it('nomme les jours relatifs', () => {
    expect(dayLabel('2026-11-26T09:00:00+01:00')).toBe("Aujourd'hui");
    expect(dayLabel('2026-11-25T23:59:00+01:00')).toBe('Hier');
    expect(dayLabel('2026-11-23T09:00:00+01:00')).toBe('Lundi 23 novembre');
    expect(relDay('2026-11-26T09:05:00+01:00')).toBe('09:05');
    expect(relDay('2026-11-25T09:05:00+01:00')).toBe('Hier');
    expect(relDay('2026-11-23T09:05:00+01:00')).toBe('Lun');
    expect(relDay('2026-11-01T09:05:00+01:00')).toBe('1 nov.');
  });

  it('shows the year of a date from another year (#429)', () => {
    expect(dayLabel('2025-11-24T10:00:00+01:00')).toBe('Lundi 24 novembre 2025');
    expect(shortDate('2025-11-24T10:00:00+01:00')).toBe('24 nov. 2025');
    expect(relDay('2025-11-24T09:05:00+01:00')).toBe('24 nov. 2025');
    // A due date (calendar day) next year, and a date-only one on 1 January read at local midnight.
    expect(shortDate('2027-01-15')).toBe('15 janv. 2027');
    expect(shortDate('2026-01-01')).toBe('1 janv.');
    // The current year keeps its short form.
    expect(dayLabel('2026-11-23T09:00:00+01:00')).toBe('Lundi 23 novembre');
    expect(shortDate('2026-11-26T10:30:06+01:00')).toBe('26 nov.');
    setLang('en');
    expect(dayLabel('2025-11-24T10:00:00+01:00')).toBe('Monday, November 24, 2025');
    expect(shortDate('2025-11-24T10:00:00+01:00')).toBe('Nov 24, 2025');
    setLang('fr');
  });

  it('names the day of an upcoming meeting without repeating its time (#447)', () => {
    // Today: the day, not the time (the rows add « · 14:00 » themselves).
    expect(upcomingDay('2026-11-26T18:00:00+01:00')).toBe("Aujourd'hui");
    expect(upcomingDay('2026-11-27T00:30:00+01:00')).toBe('Demain');
    // Within the coming week: the weekday.
    expect(upcomingDay('2026-11-30T09:30:00+01:00')).toBe('Lun');
    expect(upcomingDay('2026-12-02T09:30:00+01:00')).toBe('Mer');
    // Same weekday next week and later: a date, so they cannot be confused with this week's.
    expect(upcomingDay('2026-12-03T09:30:00+01:00')).toBe('3 déc.');
    expect(upcomingDay('2026-12-16T09:30:00+01:00')).toBe('16 déc.');
    // A planned meeting is still listed for a day after its start.
    expect(upcomingDay('2026-11-25T16:00:00+01:00')).toBe('Hier');
    expect(upcomingDay('2026-11-20T16:00:00+01:00')).toBe('20 nov.');
    expect(upcomingDay('la semaine prochaine')).toBe('la semaine prochaine');
  });

  it('names upcoming days in English', () => {
    setLang('en');
    try {
      expect(upcomingDay('2026-11-26T18:00:00+01:00')).toBe('Today');
      expect(upcomingDay('2026-11-27T09:30:00+01:00')).toBe('Tomorrow');
      expect(upcomingDay('2026-11-30T09:30:00+01:00')).toBe('Mon');
    } finally {
      setLang('fr');
    }
  });

  it('reads a date-only due date as a calendar day, in any time zone', () => {
    // Parts of the local date: independent of the process time zone (#428).
    const d = calendarDate('2026-12-05');
    expect([d.getFullYear(), d.getMonth(), d.getDate(), d.getHours(), d.getMinutes()]).toEqual([2026, 11, 5, 0, 0]);
    expect(shortDate('2026-12-05')).toBe('5 déc.');
    // An impossible day is not rolled over to the next month: shown as written.
    expect(Number.isNaN(calendarDate('2026-02-30').getTime())).toBe(true);
    expect(shortDate('2026-02-30')).toBe('2026-02-30');
    // Anything else keeps the usual parsing.
    expect(calendarDate('2026-12-05T10:00:00Z').getTime()).toBe(Date.UTC(2026, 11, 5, 10));
    expect(Number.isNaN(calendarDate('vendredi').getTime())).toBe(true);
  });

  it('isoDate utilise la date locale', () => {
    expect(isoDate(new Date('2026-11-26T23:30:00+01:00'))).toBe('2026-11-26');
  });
});

// The system's regional format (`navigator.languages`) when it is in the interface language (#445).
describe('regional format', () => {
  const system = (...langs: string[]) => vi.spyOn(navigator, 'languages', 'get').mockReturnValue(langs);
  afterEach(() => setLang('fr'));

  it('follows a US system in English: 12-hour clock, month before day', () => {
    system('en-US', 'fr-FR');
    setLang('en');
    expect(locale()).toBe('en-US');
    expect(time('2026-11-26T15:00:00+01:00')).toBe('03:00 PM');
    expect(shortDate('2026-12-05')).toBe('Dec 5');
    expect(fullDate('2026-11-26T10:30:06+01:00')).toBe('Thursday, November 26, 2026');
  });

  it('follows a French-speaking Canadian or Swiss system in French', () => {
    system('fr-CA');
    setLang('fr');
    expect(locale()).toBe('fr-CA');
    expect(time('2026-11-26T15:00:00+01:00')).toBe('15 h 00');
    system('de-CH', 'fr-CH');
    expect(locale()).toBe('fr-CH');
  });

  it('takes the first system language in the interface language', () => {
    system('fr-BE', 'en-AU', 'en-US');
    setLang('en');
    expect(locale()).toBe('en-AU');
  });

  it('falls back to British English and France French otherwise', () => {
    system('de-DE', 'fr-FR');
    setLang('en');
    expect(locale()).toBe('en-GB');
    expect(time('2026-11-26T15:00:00+01:00')).toBe('15:00');
    expect(shortDate('2026-12-05')).toBe('5 Dec');
    system('en-US');
    setLang('fr');
    expect(locale()).toBe('fr-FR');
    expect(shortDate('2026-12-05')).toBe('5 déc.');
  });

  it('ignores a system language without a region, or a malformed one', () => {
    system('en', 'fr');
    setLang('en');
    expect(locale()).toBe('en-GB');
    system('en_US', 'en-CA');
    expect(locale()).toBe('en-CA');
    system('en_US');
    expect(locale()).toBe('en-GB');
    expect(time('2026-11-26T15:00:00+01:00')).toBe('15:00');
  });
});

describe('durées', () => {
  it('formate les durées de réunion', () => {
    expect(duration('2026-11-26T10:00:00+01:00', '2026-11-26T10:17:40+01:00')).toBe('17 min');
    expect(duration('2026-11-26T10:00:00+01:00', '2026-11-26T11:05:00+01:00')).toBe('1 h 05');
    expect(duration('2026-11-26T14:58:00+01:00', null)).toBe('2 min');
    // Jamais négative.
    expect(duration('2026-11-26T16:00:00+01:00', null)).toBe('0 min');
  });

  it('formate les décalages', () => {
    expect(clockDuration(0)).toBe('0:00');
    expect(clockDuration(65)).toBe('1:05');
    expect(clockDuration(3725)).toBe('1:02:05');
    expect(offset(640.8)).toBe('10:40');
    expect(offset(null)).toBe('');
    expect(offset(-3)).toBe('0:00');
  });
});

describe('libellés', () => {
  it('connaît l’intention « stop »', () => {
    expect(INTENT_LABEL.stop).toBe('Arrêt de l’écoute');
    expect(STATUS_LABEL.refused).toBe('Refusée');
    expect(STATUS_LABEL.done).toBe('Terminée');
  });
  it('cap met une majuscule', () => {
    expect(cap('lundi')).toBe('Lundi');
    expect(cap('')).toBe('');
  });
});

describe('highlight', () => {
  it('échappe le HTML avant de surligner', () => {
    expect(highlight('<b>ms-booking</b> & co', 'booking')).toBe('&lt;b&gt;ms-<mark>booking</mark>&lt;/b&gt; &amp; co');
  });
  it('surligne plusieurs termes, sans tenir compte de la casse', () => {
    expect(highlight('Export Brindille quotidien', 'brindille export')).toBe('<mark>Export</mark> <mark>Brindille</mark> quotidien');
  });
  it('ignore les termes d’un caractère et les caractères spéciaux', () => {
    expect(highlight('a (b) c', 'a')).toBe('a (b) c');
    expect(highlight('prix 3.5 (env.)', '(env.)')).toBe('prix 3.5 (<mark>env</mark>.)');
  });
  // The full-text index folds accents and case and matches each query word as a prefix
  // (`tokenize='unicode61 remove_diacritics 2'`, `fts_query`): the highlight matches the same way.
  it('matches a query typed without accents and keeps the accents of the text (#431)', () => {
    expect(highlight('le verrou de créneau', 'creneau')).toBe('le verrou de <mark>créneau</mark>');
    expect(highlight('Prochaine échéance vendredi', 'echeance')).toBe('Prochaine <mark>échéance</mark> vendredi');
  });
  it('matches a query typed with accents the text does not have', () => {
    expect(highlight('reunion de lundi', 'réunion')).toBe('<mark>reunion</mark> de lundi');
  });
  it('folds case on accented letters', () => {
    expect(highlight('ÉTÉ indien', 'été')).toBe('<mark>ÉTÉ</mark> indien');
    expect(highlight('Été indien', 'ETE')).toBe('<mark>Été</mark> indien');
  });
  it('ignores punctuation around the query terms', () => {
    expect(highlight('APP-1260 estimé', 'APP-1260,')).toBe('<mark>APP-1260</mark> estimé');
    expect(highlight('le budget du trimestre', 'budget,')).toBe('le <mark>budget</mark> du trimestre');
    expect(highlight('le verrou tient', 'verrou?')).toBe('le <mark>verrou</mark> tient');
    expect(highlight('le budget du trimestre', '« budget »')).toBe('le <mark>budget</mark> du trimestre');
    // "-" and "_" separate words in the index, as in the query.
    expect(highlight('ticket APP 1260', 'APP-1260')).toBe('ticket <mark>APP 1260</mark>');
    expect(highlight('<a> & b', '- , ?')).toBe('&lt;a&gt; &amp; b');
  });
  it('highlights several folded terms, the longest match first', () => {
    expect(highlight('Réunion budget : décision reportée', 'decision reunion')).toBe(
      '<mark>Réunion</mark> budget : <mark>décision</mark> reportée',
    );
    expect(highlight('budgétaire', 'bud budget')).toBe('<mark>budgét</mark>aire');
  });
  it('matches the start of a word only, like the prefix search', () => {
    expect(highlight('le budget', 'dget')).toBe('le budget');
    expect(highlight('Prochaine échéance', 'echea')).toBe('Prochaine <mark>échéa</mark>nce');
  });
  it('keeps decomposed accents inside the highlight', () => {
    // "é" written as "e" + U+0301 (combining acute accent), as some sources send it.
    expect(highlight('cre\u0301neau libre', 'creneau')).toBe('<mark>cre\u0301neau</mark> libre');
  });
  it('maps positions back correctly after characters that fold to another length', () => {
    // NFD turns "ǖ" into three code points (folded to "u") and "한" into three jamo;
    // the emoji is two UTF-16 units.
    expect(highlight('ǖ 한 😀 créneau, puis réunion', 'reunion creneau')).toBe(
      'ǖ 한 😀 <mark>créneau</mark>, puis <mark>réunion</mark>',
    );
    expect(highlight('lǖ 한국 créneau', 'lu 한국')).toBe('<mark>lǖ</mark> <mark>한국</mark> créneau');
  });
  it('still escapes HTML around and inside the highlights', () => {
    expect(highlight('<i>réunion</i> & "été"', 'reunion ete')).toBe(
      '&lt;i&gt;<mark>réunion</mark>&lt;/i&gt; &amp; &quot;<mark>été</mark>&quot;',
    );
    // Never matches inside an entity added by the escaping.
    expect(highlight('a<b & c', 'lt amp')).toBe('a&lt;b &amp; c');
    expect(highlight('x &amp; y', 'amp')).toBe('x &amp;<mark>amp</mark>; y');
  });
});

describe('debounce', () => {
  it('n’appelle qu’une fois, avec les derniers arguments', () => {
    const fn = vi.fn();
    const d = debounce(fn, 200);
    d(1);
    d(2);
    vi.advanceTimersByTime(199);
    expect(fn).not.toHaveBeenCalled();
    d(3);
    vi.advanceTimersByTime(200);
    expect(fn).toHaveBeenCalledTimes(1);
    expect(fn).toHaveBeenCalledWith(3);
  });
});

describe('cleanSnippet', () => {
  it('keeps the quotation marks of the original text around a searched word', () => {
    expect(cleanSnippet('on garde le « verrou » de créneau', 'verrou')).toBe('on garde le « verrou » de créneau');
    expect(cleanSnippet('Je relancerai le support «Brindille» cet après-midi.', 'brindille')).toBe('Je relancerai le support «Brindille» cet après-midi.');
    expect(cleanSnippet('Il a dit « garder » puis «Brindille».', 'Brindille')).toBe('Il a dit « garder » puis «Brindille».');
  });
  it('nettoie la syntaxe markdown des comptes rendus', () => {
    expect(cleanSnippet('...verrou de créneau, export «Brindille». ## Décisions - garder le **verrou** `SlotLock`...', 'brindille'))
      .toBe('…verrou de créneau, export «Brindille». Décisions · garder le verrou SlotLock…');
  });
  it('garde les tirets des noms composés', () => {
    expect(cleanSnippet('- erreurs ms-booking - hier', 'x')).toBe('erreurs ms-booking · hier');
  });
});

describe('stripLeadingIcon', () => {
  it('retire le pictogramme de tête', () => {
    expect(stripLeadingIcon('⚠️ « Sténo » n’a qu’une syllabe')).toBe('« Sténo » n’a qu’une syllabe');
    expect(stripLeadingIcon('Sans icône')).toBe('Sans icône');
  });
});

describe('shortDuration', () => {
  it('formate la durée d’une recherche', () => {
    expect(shortDuration('2026-11-27T12:40:38+01:00', '2026-11-27T12:40:46+01:00')).toBe('8 s');
    expect(shortDuration('2026-11-27T12:40:38+01:00', '2026-11-27T12:42:14+01:00')).toBe('1 min 36 s');
    expect(shortDuration(null, '2026-11-27T12:42:14+01:00')).toBeNull();
  });
});
