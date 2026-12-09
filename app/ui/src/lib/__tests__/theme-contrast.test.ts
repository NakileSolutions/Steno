import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { COLOR_THEMES, DEFAULT_THEME as UI_DEFAULT } from '../themes';
import en from '../i18n/en/index';
import { THEMED, contrast, over, painted, worsePairings } from './themeContrast';
import { DEFAULT_THEME, type Scheme, defaultTokens, ownTokens, parseColour, rawTokens, resolveAll, themeIds, themeTokens } from './themeTokens';

// Colour themes (`profile.color_theme`, `:root[data-theme='…']` in app.css). Every theme sets the
// same tokens in light and in dark, so none falls back to a default colour that would not suit it.
// WCAG: the tinted themes keep, pairing by pairing, the level the default theme reaches (the other
// contrast tests check the default, and run on every theme too); every theme also meets the
// minimums below, and "Contraste élevé" reaches 7:1 (WCAG 1.4.6, AAA) for its text.

const root = join(__dirname, '../../../../..');
const SCHEMES: Scheme[] = ['light', 'dark'];
const TINTED = ['ocean', 'lagoon', 'forest', 'olive', 'sand', 'terracotta', 'peony', 'dusk', 'amethyst', 'graphite'];
const AAA = ['contrast'];
const MIN_ACCENT_DISTANCE = 8;
const literal = (v: string) => !/var\(/.test(v);
/** OKLab distance × 100 between two opaque colours (Björn Ottosson's matrices). */
function deltaE(x: number[], y: number[]): number {
  const lab = ([r, g, b]: number[]) => {
    const [lr, lg, lb] = [r, g, b].map((c) => {
      const v = c / 255;
      return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
    });
    const l = Math.cbrt(0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb);
    const m = Math.cbrt(0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb);
    const s = Math.cbrt(0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb);
    return [
      0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
      1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
      0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
    ];
  };
  const [a, b] = [lab(x), lab(y)];
  return 100 * Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]);
}
const colour = (v: string) => {
  const c = parseColour(v);
  if (!c) throw new Error(`not a colour: ${v}`);
  return c;
};

describe('colour themes', () => {
  it('are the same list, with the same icons, in the core, the interface and app.css', () => {
    const core = readFileSync(join(root, 'crates/steno-core/src/settings/mod.rs'), 'utf8');
    const list = core.match(/pub const COLOR_THEMES: &\[\(&str, &str\)\] = &\[([^\]]*)\]/)?.[1] ?? '';
    const pairs = [...list.matchAll(/\("([\w-]+)",\s*"([\w-]+)"\)/g)].map((m) => [m[1], m[2]]);
    expect(pairs).toEqual(COLOR_THEMES.map((th) => [th.id, th.icon]));
    expect(COLOR_THEMES[0].id).toBe(DEFAULT_THEME);
    expect(UI_DEFAULT).toBe(DEFAULT_THEME);
    expect(themeIds).toEqual(COLOR_THEMES.slice(1).map((th) => th.id));
  });

  it('have an English name (shown with `t(label)`, which the i18n test cannot see)', () => {
    expect(new Set(COLOR_THEMES.map((th) => th.label)).size).toBe(COLOR_THEMES.length);
    expect([...COLOR_THEMES.map((th) => th.label), 'Assortie au thème'].filter((l) => !(l in en))).toEqual([]);
  });

  for (const theme of themeIds) {
    it(`${theme}: sets every themed colour, in light and in dark, and nothing else`, () => {
      for (const scheme of SCHEMES) {
        const own = ownTokens(theme, scheme);
        const def = defaultTokens(scheme);
        const expected = THEMED.filter((k) => def[k] !== undefined && literal(def[k]));
        expect(Object.keys(own).filter((k) => !THEMED.includes(k)), `${scheme}: tokens no theme should set`).toEqual([]);
        expect(expected.filter((k) => own[k] === undefined), `${scheme}: missing`).toEqual([]);
      }
    });
  }

  for (const scheme of SCHEMES) {
    const base = (() => {
      const raw = defaultTokens(scheme);
      return painted(raw, resolveAll(raw));
    })();
    for (const theme of TINTED.filter((th) => themeIds.includes(th))) {
      it(`${theme} ${scheme}: no pairing falls below the WCAG level it reaches in the default theme`, () => {
        const raw = rawTokens(theme, scheme);
        expect(worsePairings(base, painted(raw, resolveAll(raw)), 20)).toEqual([]);
      });
    }
  }

  for (const theme of [DEFAULT_THEME, ...themeIds]) {
    for (const scheme of SCHEMES) {
      const t = themeTokens(theme, scheme);
      const text = AAA.includes(theme) ? 7 : 4.5;
      it(`${theme} ${scheme}: text, links and focus stand out on every surface`, () => {
        const low: string[] = [];
        const need = (fg: string, bg: string, min: number) => {
          const b = colour(t[bg]);
          const f = colour(t[fg]);
          const c = contrast(f[3] >= 1 ? f : over(f, b), b);
          if (c < min) low.push(`${fg} on ${bg}: ${c.toFixed(2)} < ${min}`);
        };
        // The levels the default theme gives: the faintest text (`--text-3`, `--side-text-3`) is
        // for hints and placeholders, on the page and on cards (4.5:1) or in the sidebar (3:1).
        for (const bg of ['bg', 'bg-2', 'surface', 'surface-2']) {
          for (const fg of ['text', 'text-2', 'accent-text']) need(fg, bg, text);
          need('focus', bg, 3);
          need('accent', bg, 3);
        }
        for (const bg of ['bg', 'surface']) need('text-3', bg, text);
        for (const bg of ['accent', 'accent-hover']) need('accent-ink', bg, text);
        for (const bg of ['side-1', 'side-2', 'side-3']) {
          for (const fg of ['side-text', 'side-text-2']) need(fg, bg, text);
          need('side-text-3', bg, AAA.includes(theme) ? 4.5 : 3);
          need('side-accent', bg, 3);
        }
        expect(low).toEqual([]);
      });
    }
  }

  // Themes must not look alike: two tinted themes (and the default) differ clearly by their accent,
  // the colour of buttons, links and selection, in light and in dark. Distance: OKLab ΔE × 100
  // (about 2 is a just-noticeable difference). "Contraste élevé" and "Minuit" are not tints.
  it('are not too close to one another', () => {
    const ids = [DEFAULT_THEME, ...TINTED];
    const close: string[] = [];
    for (const scheme of SCHEMES) {
      for (let i = 0; i < ids.length; i++) {
        for (const other of ids.slice(i + 1)) {
          const [a, b] = [themeTokens(ids[i], scheme), themeTokens(other, scheme)];
          const d = deltaE(colour(a.accent), colour(b.accent));
          if (d < MIN_ACCENT_DISTANCE) close.push(`${ids[i]}/${other} ${scheme}: accent ΔE ${d.toFixed(1)}`);
        }
      }
    }
    expect(close).toEqual([]);
  });

  it('show their own colours on their card in Settings', () => {
    for (const th of COLOR_THEMES) {
      for (const scheme of SCHEMES) {
        const t = themeTokens(th.id, scheme);
        const p = th.preview[scheme];
        const line = over(colour(t['line-strong']), colour(t.surface));
        const hex = (c: number[]) => `#${c.map((x) => Math.round(x).toString(16).padStart(2, '0')).join('')}`;
        expect({ side: p.side, bg: p.bg, surface: p.surface, line: p.line, accent: p.accent }, `${th.id} ${scheme}`).toEqual({
          side: t['side-1'],
          bg: t.bg,
          surface: t.surface,
          line: hex(line),
          accent: t.accent,
        });
      }
    }
  });
});
