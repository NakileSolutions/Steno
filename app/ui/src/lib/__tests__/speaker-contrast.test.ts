import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

// WCAG 1.4.3 (contrast, minimum): speaker names, avatar initials, the transcript tab's speaker
// chips and the original label of a renamed speaker are text drawn in (or over) the speaker's
// colour, so they must reach 4.5:1 for every speaker colour in both themes (#276). The colours
// and the rules are read from the stylesheets themselves, and tints are composited the way the
// browser does (`color-mix(in srgb, …)` then alpha over the surface, then `opacity`).

const read = (path: string) => readFileSync(join(__dirname, path), 'utf8');
const css = read('../../app.css');
const live = read('../../routes/Live.svelte');
const transcript = read('../../routes/meeting/TranscriptTab.svelte');

/** Body of the first block opened by `selector {`, braces balanced. */
function block(source: string, selector: string): string {
  const start = source.indexOf(`${selector} {`);
  if (start < 0) throw new Error(`no block for ${selector}`);
  let depth = 0;
  for (let i = source.indexOf('{', start); i < source.length; i++) {
    if (source[i] === '{') depth++;
    else if (source[i] === '}' && --depth === 0) return source.slice(source.indexOf('{', start) + 1, i);
  }
  throw new Error(`unclosed block for ${selector}`);
}

/** Body of the rule whose selector list is exactly `selector`, at the start of a line. */
function rule(source: string, selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const m = new RegExp(`^[ \\t]*${escaped} \\{([^}]*)\\}`, 'm').exec(source);
  if (!m) throw new Error(`no rule for ${selector}`);
  return m[1];
}

/** Value of `property` in a rule body (custom properties excluded), or undefined. */
function decl(body: string, property: string): string | undefined {
  return new RegExp(`(?:^|[;{\\s])${property}:\\s*([^;]+);`).exec(body)?.[1].trim();
}

function tokens(body: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const m of body.matchAll(/--([\w-]+):\s*(#[0-9a-f]{6})\s*;/gi)) out[m[1]] = m[2].toLowerCase();
  return out;
}

const light = tokens(block(css, ':root'));
const dark = { ...light, ...tokens(block(block(css, '@media (prefers-color-scheme: dark)'), ':root')) };

type Rgb = [number, number, number];
/** A colour with its alpha, components not premultiplied. */
type Rgba = [number, number, number, number];
const rgb = (hex: string): Rgb => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)) as Rgb;
const channel = (c: number) => {
  const s = c / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
};
const luminance = ([r, g, b]: Rgb) => 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
const contrast = (a: Rgb, b: Rgb) => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};
/** `fg` painted over an opaque `bg`. */
const over = ([r, g, b, a]: Rgba, bg: Rgb): Rgb => [r, g, b].map((c, i) => c * a + bg[i] * (1 - a)) as Rgb;

/** Splits on the commas that are not inside parentheses. */
function args(list: string): string[] {
  const out: string[] = [];
  let depth = 0;
  let from = 0;
  for (let i = 0; i < list.length; i++) {
    if (list[i] === '(') depth++;
    else if (list[i] === ')') depth--;
    else if (list[i] === ',' && depth === 0) {
      out.push(list.slice(from, i).trim());
      from = i + 1;
    }
  }
  out.push(list.slice(from).trim());
  return out;
}

/** Evaluates the colour values these rules use: hex, `transparent`, `var()` and `color-mix(in srgb)`. */
function paint(value: string, vars: Record<string, string>): Rgba {
  const v = value.trim();
  if (v === 'transparent') return [0, 0, 0, 0];
  if (/^#[0-9a-f]{6}$/i.test(v)) return [...rgb(v), 1];
  let m = /^var\((--[\w-]+)(?:,(.*))?\)$/s.exec(v);
  if (m) {
    const name = m[1].slice(2);
    if (vars[name] !== undefined) return paint(vars[name], vars);
    if (m[2] !== undefined) return paint(m[2], vars);
    throw new Error(`undefined ${m[1]}`);
  }
  m = /^color-mix\(in srgb,(.*)\)$/s.exec(v);
  if (m) {
    const [one, two] = args(m[1]).map((part) => {
      const pct = /\s(\d+(?:\.\d+)?)%$/.exec(part);
      return { color: paint(pct ? part.slice(0, pct.index) : part, vars), p: pct ? Number(pct[1]) / 100 : undefined };
    });
    const p1 = one.p ?? 1 - (two.p ?? 0.5);
    const p2 = two.p ?? 1 - p1;
    // Interpolation with premultiplied alpha, as CSS Color 5 specifies.
    const a = one.color[3] * p1 + two.color[3] * p2;
    if (a === 0) return [0, 0, 0, 0];
    const c = [0, 1, 2].map((i) => (one.color[i] * one.color[3] * p1 + two.color[i] * two.color[3] * p2) / a);
    return [c[0], c[1], c[2], a];
  }
  throw new Error(`unsupported colour ${v}`);
}

const liveCss = live.slice(live.indexOf('<style>'));
const transcriptCss = transcript.slice(transcript.indexOf('<style>'));

const avatar = rule(css, '.avatar');
const who = rule(liveCss, '.who');
const sp = rule(transcriptCss, '.sp');
const chip = rule(transcriptCss, '.toolbar .sp');
const chipHover = rule(transcriptCss, '.sp:hover');
const mini = rule(transcriptCss, '.avatar.mini');
const orig = rule(transcriptCss, '.orig');

const colour = (body: string, fallback?: string) => {
  const value = decl(body, 'color') ?? fallback;
  if (!value) throw new Error('no colour');
  return value;
};

for (const [theme, t] of [['light', light], ['dark', dark]] as const) {
  const speakers = Object.keys(t).filter((k) => k.startsWith('sp-'));
  const surface = rgb(t.surface);

  describe(`speaker colours, ${theme} theme (WCAG 1.4.3)`, () => {
    it('defines the six speaker colours', () => {
      expect(speakers.sort()).toEqual(['sp-1', 'sp-2', 'sp-3', 'sp-4', 'sp-5', 'sp-me']);
    });

    for (const speaker of speakers) {
      const vars = { ...t, c: `var(--${speaker})` };
      const ratio = (fg: string, bg: Rgb, opacity = 1) => {
        const [r, g, b, a] = paint(fg, vars);
        return contrast(over([r, g, b, a * opacity], bg), bg);
      };

      it(`--${speaker}: live speaker name reaches 4.5:1 on the surface`, () => {
        expect(ratio(colour(who), surface)).toBeGreaterThanOrEqual(4.5);
      });

      it(`--${speaker}: avatar initial reaches 4.5:1 on its tint`, () => {
        const tint = over(paint(decl(avatar, 'background') ?? '', vars), surface);
        expect(ratio(colour(avatar), tint)).toBeGreaterThanOrEqual(4.5);
        // The toolbar's mini avatar keeps its own colour if it sets one, the global one otherwise.
        expect(ratio(colour(mini, colour(avatar)), tint)).toBeGreaterThanOrEqual(4.5);
      });

      it(`--${speaker}: transcript speaker name and chip reach 4.5:1, hovered or not`, () => {
        const name = colour(sp);
        for (const body of [sp, chip, chipHover]) {
          const bg = over(paint(decl(body, 'background') ?? 'transparent', vars), surface);
          expect(ratio(name, bg)).toBeGreaterThanOrEqual(4.5);
        }
      });

      it(`--${speaker}: original label of a renamed speaker reaches 4.5:1 on its chip`, () => {
        const opacity = Number(decl(orig, 'opacity') ?? 1);
        for (const body of [sp, chip, chipHover]) {
          const bg = over(paint(decl(body, 'background') ?? 'transparent', vars), surface);
          expect(ratio(colour(orig, colour(sp)), bg, opacity)).toBeGreaterThanOrEqual(4.5);
        }
      });
    }
  });
}
