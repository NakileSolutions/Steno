// WCAG check shared by `theme-contrast.test.ts` and the script that tunes the themes. The default
// theme (Sténo) is checked pairing by pairing by the other contrast tests (buttons, segmented
// controls, sidebar, search marks…). A theme replaces the colour tokens below, so it is enough
// that every pairing involving one of them keeps, in every theme and appearance, the WCAG level
// the default theme reaches: 4.5:1 (text), 3:1 (large text, focus rings, borders, icons) or
// neither. The pairings: every colour the styles paint (tokens and literal colours of app.css and
// of each component's <style>, `color-mix()` included) as a foreground, against every opaque
// background a theme paints, and every translucent colour over each of them.
// Erasable TypeScript only: the palette script imports it with Node's type stripping.

import { type Rgba, paintedExpressions, parseColour, resolve } from './themeTokens.ts';

/** The tokens a colour theme replaces. */
export const THEMED = [
  'bg', 'bg-2', 'surface', 'surface-2', 'surface-3', 'text', 'text-2', 'text-3', 'line', 'line-strong', 'field-border',
  'hover', 'selected', 'accent', 'accent-hover', 'accent-ink', 'accent-text', 'accent-soft', 'accent-soft-2',
  'accent-line', 'focus', 'offer-bg', 'offer-line', 'offer-ic-bg', 'offer-ic', 'side-glow', 'side-1', 'side-2', 'side-3',
  'peek-bg', 'side-text', 'side-text-2', 'side-text-3', 'side-hover', 'side-active', 'side-line', 'side-accent',
  'side-accent-text', 'side-accent-strong', 'start-1', 'start-2', 'start-hover-1', 'start-hover-2', 'start-active-1',
  'start-active-2',
];

/** Themed tokens painted as foregrounds (text, borders, rings, icons), and as backgrounds: opaque
 *  surfaces, over which every translucent background and foreground is painted, and tints. */
const FG_TOKENS = ['text', 'text-2', 'text-3', 'line', 'line-strong', 'field-border', 'accent', 'accent-ink', 'accent-text',
  'accent-line', 'focus', 'offer-line', 'offer-ic', 'side-text', 'side-text-2', 'side-text-3', 'side-line', 'side-accent',
  'side-accent-text'];
const BASES = ['bg', 'bg-2', 'surface', 'surface-2', 'surface-3', 'side-1', 'side-2', 'side-3', 'accent', 'accent-hover',
  'side-accent-strong', 'start-1', 'start-2', 'start-hover-1', 'start-hover-2', 'start-active-1', 'start-active-2'];
const TINTS = ['hover', 'selected', 'accent-soft', 'accent-soft-2', 'offer-bg', 'offer-ic-bg', 'side-hover', 'side-active', 'side-glow', 'peek-bg'];

type Rgb = [number, number, number];
const channel = (c: number) => {
  const s = c / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
};
export const luminance = ([r, g, b]: Rgb | Rgba) => 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
const ratio = (la: number, lb: number) => (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
export const contrast = (a: Rgb | Rgba, b: Rgb | Rgba) => ratio(luminance(a), luminance(b));
export const over = (fg: Rgba, bg: Rgb | Rgba): Rgb => [0, 1, 2].map((i) => fg[i] * fg[3] + bg[i] * (1 - fg[3])) as Rgb;
export const level = (c: number) => (c >= 4.5 ? 2 : c >= 3 ? 1 : 0);

/** The colours of a CSS value (several for a gradient). */
function colours(value: string): Rgba[] {
  const out: Rgba[] = [];
  for (const m of value.matchAll(/rgba?\([^)]*\)|#[0-9a-fA-F]{6}\b|#[0-9a-fA-F]{3}\b|\b(?:white|black)\b/g)) {
    const c = parseColour(m[0]);
    if (c) out.push(c);
  }
  return out;
}

/** Tokens whose value comes from a themed token (`--brand: var(--accent)`, `--side-bg`…). */
function themedNames(raw: Record<string, string>): Set<string> {
  const names = new Set(THEMED);
  for (let grew = true; grew; ) {
    grew = false;
    for (const [k, v] of Object.entries(raw)) {
      if (!names.has(k) && [...v.matchAll(/var\(--([\w-]+)\)/g)].some((m) => names.has(m[1]))) {
        names.add(k);
        grew = true;
      }
    }
  }
  return names;
}

export interface Painted {
  /** Foregrounds, keyed the same in every theme: opaque, or translucent (painted over each background). */
  fg: Map<string, Rgba>;
  /** Inks painted only on their rule's own backgrounds: the keys of those backgrounds' expressions. */
  on: Map<string, string[]>;
  /** Opaque backgrounds: the surfaces, opaque backgrounds of the styles, and every translucent
   *  background painted over each surface. */
  bg: Map<string, Rgb>;
  themed: Set<string>;
}

const EXPRESSIONS = paintedExpressions();

/** Every colour painted with the tokens `raw` (as written) and `resolved`. */
export function painted(raw: Record<string, string>, resolved: Record<string, string>): Painted {
  const themedTokens = themedNames(raw);
  const themed = new Set<string>();
  const fg = new Map<string, Rgba>();
  const opaqueBg = new Map<string, Rgb>();
  const tints = new Map<string, Rgba>();
  const addBg = (key: string, c: Rgba, isThemed: boolean) => {
    if (c[3] === 0) return;
    if (c[3] >= 1) opaqueBg.set(key, [c[0], c[1], c[2]]);
    else tints.set(key, c);
    if (isThemed) themed.add(key);
  };
  const addFg = (key: string, c: Rgba, isThemed: boolean) => {
    if (c[3] === 0) return;
    fg.set(key, c);
    if (isThemed) themed.add(key);
  };
  for (const name of FG_TOKENS) colours(resolved[name] ?? '').forEach((c, i) => addFg(`fg --${name}[${i}]`, c, true));
  for (const name of [...BASES, ...TINTS]) colours(resolved[name] ?? '').forEach((c, i) => addBg(`--${name}[${i}]`, c, true));
  const on = new Map<string, string[]>();
  for (const { expr, role, on: own } of EXPRESSIONS) {
    let value: string;
    try {
      value = resolve(expr, resolved);
    } catch {
      continue;
    }
    const isThemed = [...expr.matchAll(/var\(--([\w-]+)\)/g)].some((m) => themedTokens.has(m[1]));
    const found = colours(value);
    // A token used whole for a gradient (`var(--side-bg)`): its own tokens are there.
    if (found.length !== 1) continue;
    if (role === 'fg') {
      addFg(`fg ${expr}`, found[0], isThemed);
      if (own) on.set(`fg ${expr}`, own);
    }
    else addBg(expr, found[0], isThemed);
  }
  // Surfaces: the themed opaque tokens, the collapsed sidebar's panel over the page, the glow.
  const bases = new Map<string, Rgb>(BASES.filter((n) => opaqueBg.has(`--${n}[0]`)).map((n) => [`--${n}[0]`, opaqueBg.get(`--${n}[0]`)!] as [string, Rgb]));
  const peek = tints.get('--peek-bg[0]');
  if (peek) for (const under of ['--bg[0]', '--surface[0]']) if (bases.has(under)) bases.set(`peek over ${under}`, over(peek, bases.get(under)!));
  const glow = tints.get('--side-glow[0]');
  if (glow && bases.has('--side-1[0]')) bases.set('glow over --side-1[0]', over(glow, bases.get('--side-1[0]')!));
  for (const k of bases.keys()) themed.add(k);
  const bg = new Map<string, Rgb>([...opaqueBg, ...bases]);
  // Tints go over the page and the sidebar, not over the filled buttons. A tint that is not the
  // theme's (a search mark, a state colour) counts with a themed foreground only: which surface it
  // is painted on is for its own test (search marks, status labels…), run on every theme.
  const areas = [...bases].filter(([b]) => !/^--(accent|accent-hover|side-accent-strong|start-[\w-]+)\[0\]$/.test(b));
  for (const [k, c] of tints) {
    if (k === '--peek-bg[0]' || k === '--side-glow[0]') continue;
    for (const [b, base] of areas) {
      bg.set(`${k} over ${b}`, over(c, base));
      if (themed.has(k)) themed.add(`${k} over ${b}`);
    }
  }
  return { fg, on, bg, themed };
}

// The two areas of the window. The page's tokens are painted on the page (the accent's filled
// buttons included) and the sidebar's on the sidebar (its collapsed panel, `peek`, and its own
// buttons, `start-*`, included); colours that are not a theme's belong to both.
const SIDE_TOKEN = /^(side-[\w-]+|peek-bg|start-[\w-]+)$/;
type Area = 'page' | 'side';
function areasOfTokens(names: string[]): Set<Area> {
  const themedNames = names.filter((n) => THEMED.includes(n));
  if (themedNames.length === 0) return new Set(['page', 'side']);
  const areas = new Set<Area>(themedNames.map((n) => (SIDE_TOKEN.test(n) ? 'side' : 'page')));
  return areas.size === 1 ? areas : new Set(['page', 'side']);
}
const tokensOf = (key: string) => [...key.matchAll(/--([\w-]+)/g)].map((m) => m[1]);
/** The area a foreground (`fg …`) or a background is painted in: a composite takes its surface's. */
export function areaOf(key: string): Set<Area> {
  if (key.startsWith('fg ')) return areasOfTokens(tokensOf(key.slice(3)));
  if (/(^|over )peek over /.test(key) || /(^|over )glow over /.test(key)) return new Set(['side']);
  const surface = key.split(' over ').at(-1) ?? key;
  return areasOfTokens(tokensOf(surface));
}
const meet = (a: Set<Area>, b: Set<Area>) => [...a].some((x) => b.has(x));

/** The pairings of `mine` that fall below the WCAG level they reach in `base`: each foreground
 *  (a translucent one painted over the background) against each background of its area. */
export function worsePairings(base: Painted, mine: Painted, limit = 50): string[] {
  const out: string[] = [];
  const ratioOf = (f: Rgba, b: Rgb) => contrast(f[3] >= 1 ? f : over(f, b), b);
  for (const [f, bfc] of base.fg) {
    const mfc = mine.fg.get(f);
    if (!mfc) continue;
    const fThemed = base.themed.has(f);
    const fArea = areaOf(f);
    const own = base.on.get(f);
    for (const [b, bbc] of base.bg) {
      // An ink with backgrounds of its own: on those only (alone, or over a surface).
      if (own && !own.some((e) => b === e || b.startsWith(`${e} over `))) continue;
      if (!(fThemed || base.themed.has(b))) continue;
      if (!meet(fArea, areaOf(b))) continue;
      const mbc = mine.bg.get(b);
      if (!mbc) continue;
      const was = ratioOf(bfc, bbc);
      const want = level(was);
      if (want === 0) continue;
      const got = ratioOf(mfc, mbc);
      if (level(got) < want) {
        out.push(`${f} on ${b}: ${got.toFixed(2)}:1 (default ${was.toFixed(2)}:1)`);
        if (out.length >= limit) return out;
      }
    }
  }
  return out;
}
