import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { asBlock, everyTheme, rawTokens, type Scheme } from './themeTokens';

// WCAG 1.4.11 (non-text contrast): a text field sits on a background of the same colour as the
// card around it, so its 1 px border is the only thing that shows where it is. That border must
// reach 3:1 against the colours next to it, in both themes, at rest and on hover; focus must stay
// distinct from the stronger resting border. The colours are read from the stylesheets themselves
// so that a later change to a theme token or to a field rule cannot bring the 1.32:1 border back
// (#282).

const src = join(__dirname, '../..');
const read = (path: string) => readFileSync(join(src, path), 'utf8');
const css = read('app.css');

/** Body of the first block opened by `selector {` (at the start of a line or after a space). */
function block(source: string, selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const start = source.search(new RegExp(`(^|\\s)${escaped} \\{`, 'm'));
  if (start < 0) throw new Error(`no block for ${selector}`);
  const open = source.indexOf('{', start);
  let depth = 0;
  for (let i = open; i < source.length; i++) {
    if (source[i] === '{') depth++;
    else if (source[i] === '}' && --depth === 0) return source.slice(open + 1, i);
  }
  throw new Error(`unclosed block for ${selector}`);
}

/** Every `--name: value;` of a block, values as written. */
function tokens(body: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const m of body.matchAll(/--([\w-]+):\s*([^;]+);/g)) out[m[1]] = m[2].trim();
  return out;
}

const themes = everyTheme().map(([name, t, scheme]) => [name, tokens(asBlock(t)), scheme] as const);

type Rgb = [number, number, number];
const hex = (h: string): Rgb => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16)) as Rgb;
const channel = (c: number) => {
  const s = c / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
};
const luminance = ([r, g, b]: Rgb) => 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
const contrast = (a: Rgb, b: Rgb) => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};
const over = (fg: Rgb, alpha: number, bg: Rgb): Rgb => fg.map((c, i) => c * alpha + bg[i] * (1 - alpha)) as Rgb;

/**
 * A colour as written in the stylesheets, painted over `bg`: `#rrggbb`, `rgba(r, g, b, a)`,
 * `var(--token)` or `color-mix(in srgb, var(--token) p%, transparent)`.
 */
function paint(value: string, theme: Record<string, string>, bg: Rgb): Rgb {
  const v = value.trim();
  if (/^#[0-9a-f]{6}$/i.test(v)) return hex(v);
  const ref = v.match(/^var\(--([\w-]+)\)$/);
  if (ref) {
    if (!(ref[1] in theme)) throw new Error(`unknown token --${ref[1]}`);
    return paint(theme[ref[1]], theme, bg);
  }
  const rgba = v.match(/^rgba\(\s*(\d+),\s*(\d+),\s*(\d+),\s*([\d.]+)\s*\)$/);
  if (rgba) return over([+rgba[1], +rgba[2], +rgba[3]], +rgba[4], bg);
  const mix = v.match(/^color-mix\(in srgb, (.+) ([\d.]+)%, transparent\)$/);
  if (mix) return over(paint(mix[1], theme, bg), +mix[2] / 100, bg);
  throw new Error(`cannot read colour ${v}`);
}

const property = (body: string, name: string) => body.match(new RegExp(`(?:^|[\\s;])${name}:\\s*([^;]+);`))?.[1].trim();
const borderColour = (body: string) => property(body, 'border')?.match(/^1px solid (.+)$/)?.[1];

// Every text field and custom search / ask box, with the rule that draws its focus.
const fields = [
  { file: 'app.css', rest: 'textarea.input', focus: '.input:focus' },
  { file: 'routes/Meetings.svelte', rest: '.searchbox', focus: '.searchbox:focus-within' },
  { file: 'routes/Search.svelte', rest: '.searchbox', focus: '.searchbox:focus-within' },
  { file: 'routes/Live.svelte', rest: '.askbox', focus: '.askbox:focus-within' },
  { file: 'routes/Tray.svelte', rest: '.ask', focus: '.ask:focus-within' },
  { file: 'routes/meeting/RequestsTab.svelte', rest: '.ask', focus: '.ask:focus-within' },
  { file: 'lib/components/TagInput.svelte', rest: '.tags', focus: '.tags:focus-within' },
];

// Every surface a field sits on: settings rows and filters (surface), Search, Live's side panel and
// the tray (bg), the other cards.
const backgrounds = ['bg', 'bg-2', 'surface', 'surface-2', 'surface-3'];

describe('text field border contrast (WCAG 1.4.11)', () => {
  for (const { file, rest, focus } of fields) {
    const source = read(file);
    const border = borderColour(block(source, rest));
    const ring = property(block(source, focus), 'box-shadow');

    it(`${file} ${rest}: drawn with the field border token, solid focus ring`, () => {
      expect(border).toBe('var(--field-border)');
      expect(ring).toMatch(/^var\(--field-ring\)/);
    });

    for (const [theme, t] of themes) {
      for (const bgName of backgrounds) {
        it(`${file} ${rest}, ${theme} theme on --${bgName}: border reaches 3:1`, () => {
          const bg = hex(t[bgName]);
          expect(contrast(paint(border ?? '', t, bg), bg)).toBeGreaterThanOrEqual(3);
        });
      }
    }
  }

  const hover = borderColour(`border: 1px solid ${property(block(css, '.input:hover:not(:focus):not(:disabled)'), 'border-color')};`);
  for (const [theme, t] of themes) {
    for (const bgName of backgrounds) {
      it(`${theme} theme on --${bgName}: hovering a field strengthens its border`, () => {
        const bg = hex(t[bgName]);
        const resting = contrast(paint('var(--field-border)', t, bg), bg);
        expect(contrast(paint(hover ?? '', t, bg), bg)).toBeGreaterThan(resting);
      });

      it(`${theme} theme on --${bgName}: focus draws a solid ring at 3:1 around the field`, () => {
        // The ring's first shadow is a 1 px band outside the border, in place of the background:
        // that band changes by 3:1 or more when the field takes the focus.
        const solid = (rawTokens(...(theme.split(' ') as [string, Scheme]))['field-ring'] ?? '').match(/^0 0 0 1px (var\(--[\w-]+\)),/)?.[1];
        expect(solid).toBe('var(--focus)');
        const bg = hex(t[bgName]);
        expect(contrast(paint(solid ?? '', t, bg), bg)).toBeGreaterThanOrEqual(3);
      });
    }
  }
});
