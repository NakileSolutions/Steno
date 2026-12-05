import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

// WCAG 1.4.3 (text contrast, AA): the white label of a solid red button (the confirm button of
// every destructive dialog, "Arrêter et rédiger") must reach 4.5:1 on its background, at rest and
// on hover, in both themes. The colours are read from app.css itself so that a later change to
// `--live-solid` or to the button rules cannot silently bring the 3.91:1 label back (#272).

const css = readFileSync(join(__dirname, '../../app.css'), 'utf8');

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

function tokens(body: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const m of body.matchAll(/--([\w-]+):\s*(#[0-9a-f]{6})\s*;/gi)) out[m[1]] = m[2].toLowerCase();
  return out;
}

const light = tokens(block(css, ':root'));
const dark = { ...light, ...tokens(block(block(css, '@media (prefers-color-scheme: dark)'), ':root')) };

type Rgb = [number, number, number];
/** `#rrggbb` or `#rgb`. */
const rgb = (hex: string): Rgb => {
  const h = hex.length === 4 ? `#${[...hex.slice(1)].map((c) => c + c).join('')}` : hex;
  return [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16)) as Rgb;
};
const channel = (c: number) => {
  const s = c / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
};
const luminance = ([r, g, b]: Rgb) => 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
const contrast = (a: Rgb, b: Rgb) => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};
/** `color-mix(in srgb, a p%, b)`. */
const mix = (a: Rgb, p: number, b: Rgb): Rgb => a.map((c, i) => c * p + b[i] * (1 - p)) as Rgb;

const decl = (body: string, prop: string) => body.match(new RegExp(`(?:^|[;\\s])${prop}:\\s*([^;]+);`))?.[1].trim();
const varName = (value: string | undefined) => value?.match(/^var\(--([\w-]+)\)$/)?.[1];

/** Background of a hover rule written `color-mix(in srgb, var(--token) p%, #hex)`, painted in theme `t`. */
function hoverBackground(body: string, t: Record<string, string>): Rgb {
  const m = decl(body, 'background')?.match(/^color-mix\(in srgb, var\(--([\w-]+)\) (\d+)%, (#[0-9a-f]{3}|#[0-9a-f]{6})\)$/i);
  if (!m) throw new Error(`unexpected hover background: ${decl(body, 'background')}`);
  return mix(rgb(t[m[1]]), Number(m[2]) / 100, rgb(m[3].toLowerCase()));
}

const solid = block(css, '.btn.danger.solid');
const solidHover = block(css, '.btn.danger.solid:hover:not(:disabled)');
const live = block(css, '.btn.live');

describe('solid red button label contrast (WCAG 1.4.3)', () => {
  it('paints a white label on a theme colour', () => {
    for (const body of [solid, live]) {
      expect(decl(body, 'color')).toBe('#fff');
      expect(varName(decl(body, 'background'))).toBeTruthy();
    }
  });

  for (const [theme, t] of [['light', light], ['dark', dark]] as const) {
    it(`${theme} theme: .btn.danger.solid reaches 4.5:1 at rest and on hover`, () => {
      const label = rgb('#ffffff');
      expect(contrast(label, rgb(t[varName(decl(solid, 'background')) ?? '']))).toBeGreaterThanOrEqual(4.5);
      expect(contrast(label, hoverBackground(solidHover, t))).toBeGreaterThanOrEqual(4.5);
    });

    it(`${theme} theme: .btn.live reaches 4.5:1`, () => {
      expect(contrast(rgb('#ffffff'), rgb(t[varName(decl(live, 'background')) ?? '']))).toBeGreaterThanOrEqual(4.5);
    });
  }
});
