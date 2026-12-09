import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { everyTheme } from './themeTokens';

// WCAG 1.4.3 (contrast, minimum): the sidebar "Démarrer l'écoute" button has a 13 px semibold label,
// normal-size text, so white must reach 4.5:1 on every part of its background, at rest, on hover and
// when pressed. The rules are read from Shell.svelte so that a later restyle cannot silently bring
// back the 3.94:1 gradient top or the `brightness(1.08)` hover (#273). The "Arrêter l'écoute"
// variant (pink text on a translucent red, over the sidebar) is checked in every theme too. The
// gradients are tokens (`--start-1`…) that each colour theme sets: every theme is checked.

const shell = readFileSync(join(__dirname, '../../routes/Shell.svelte'), 'utf8');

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

/** Value of `prop` in a block body (last declaration wins, like CSS). */
function decl(body: string, prop: string): string | undefined {
  const all = [...body.matchAll(new RegExp(`(?:^|[;{\\s])${prop}:\\s*([^;]+);`, 'g'))];
  return all.at(-1)?.[1].trim();
}

type Rgb = [number, number, number];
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
const over = (fg: Rgb, p: number, bg: Rgb): Rgb => fg.map((c, i) => c * p + bg[i] * (1 - p)) as Rgb;
const mix = (a: Rgb, b: Rgb, t: number): Rgb => a.map((c, i) => c + (b[i] - c) * t) as Rgb;

/** Every colour painted by a solid `#rrggbb` or an opaque `linear-gradient(…)` of hex stops,
 *  sampled along the gradient (stops and points in between). */
function painted(background: string | undefined): Rgb[] {
  if (!background) throw new Error('no background');
  const stops = [...background.matchAll(/#[0-9a-f]{6}\b/gi)].map((m) => rgb(m[0]));
  if (stops.length === 0) throw new Error(`background is not made of hex colours: ${background}`);
  const out: Rgb[] = [];
  for (let i = 0; i < stops.length; i++) {
    out.push(stops[i]);
    if (i + 1 < stops.length) for (let t = 0.1; t < 1; t += 0.1) out.push(mix(stops[i], stops[i + 1], t));
  }
  return out;
}

const minContrast = (fg: Rgb, background: string | undefined) => Math.min(...painted(background).map((bg) => contrast(fg, bg)));

const rest = block(shell, '.start');
const hover = block(shell, '.start:hover:not(:disabled)');
const pressed = block(shell, '.start:not(.stop):active:not(:disabled)');
const white: Rgb = [255, 255, 255];

/** `value` with each `var(--name)` replaced by the theme's token. */
const resolve = (value: string | undefined, tokens: Record<string, string>) =>
  value?.replace(/var\(--([\w-]+)\)/g, (_, name: string) => {
    if (!tokens[name]) throw new Error(`no --${name}`);
    return tokens[name];
  });

describe('"Démarrer l’écoute" button contrast (WCAG 1.4.3)', () => {
  it('has a white label', () => {
    expect(decl(rest, 'color')).toBe('#fff');
  });

  it('darkens its background on hover and when pressed, without a filter that would also dim the label', () => {
    expect(decl(hover, 'filter')).toBeUndefined();
    expect(decl(pressed, 'filter')).toBeUndefined();
    expect(decl(block(shell, '.start:active:not(:disabled)'), 'filter')).toBeUndefined();
  });

  for (const [theme, tokens] of everyTheme()) {
    const bg = (body: string) => resolve(decl(body, 'background'), tokens);
    it(`${theme}: reaches 4.5:1 everywhere on its background at rest`, () => {
      expect(minContrast(white, bg(rest))).toBeGreaterThanOrEqual(4.5);
    });

    it(`${theme}: hover darkens the background, at 4.5:1 or more`, () => {
      expect(minContrast(white, bg(hover))).toBeGreaterThanOrEqual(4.5);
      expect(minContrast(white, bg(hover))).toBeGreaterThan(minContrast(white, bg(rest)));
    });

    it(`${theme}: keeps 4.5:1 when pressed`, () => {
      expect(minContrast(white, bg(pressed))).toBeGreaterThanOrEqual(4.5);
    });
  }
});

describe('"Arrêter l’écoute" variant contrast (WCAG 1.4.3)', () => {
  const stop = block(shell, '.start.stop');
  const stopHover = block(shell, '.start.stop:hover:not(:disabled)');
  const tint = (body: string) => {
    const m = decl(body, 'background')?.match(/rgba\((\d+), (\d+), (\d+), ([\d.]+)\)/);
    if (!m) throw new Error('stop background is not an rgba() tint');
    return { color: [Number(m[1]), Number(m[2]), Number(m[3])] as Rgb, alpha: Number(m[4]) };
  };
  for (const [theme, tokens] of everyTheme()) {
    const sidebar = painted(tokens['side-bg']?.match(/linear-gradient\([^)]*\)/)?.[0]);
    it(`${theme}: the pink label reaches 4.5:1 on the red tint, at rest and on hover`, () => {
      const text = rgb(decl(stop, 'color') ?? '');
      for (const body of [stop, stopHover]) {
        const { color, alpha } = tint(body);
        for (const side of sidebar) expect(contrast(text, over(color, alpha, side))).toBeGreaterThanOrEqual(4.5);
      }
    });
  }
});
