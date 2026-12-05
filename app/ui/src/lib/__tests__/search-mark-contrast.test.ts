import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

// WCAG 1.4.1 (use of colour) and 1.4.11 (non-text contrast), issue #286: a search term matched in a
// snippet (Meetings list, Search) is wrapped in <mark>. Its pale background alone (1.2:1 in the
// light theme) cannot be the only cue: the match is also bold, and underlined with a colour that
// reaches 3:1 against the mark and against the page around it; the word itself keeps 4.5:1 on the
// mark. Colours are read from app.css; translucent ones are painted over what lies beneath.

const css = readFileSync(join(__dirname, '../../app.css'), 'utf8');

function block(source: string, selector: string): string {
  const start = source.search(new RegExp(`(^|\\n)${selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')} \\{`));
  if (start < 0) throw new Error(`no block for ${selector}`);
  let depth = 0;
  const open = source.indexOf('{', start);
  for (let i = open; i < source.length; i++) {
    if (source[i] === '{') depth++;
    else if (source[i] === '}' && --depth === 0) return source.slice(open + 1, i);
  }
  throw new Error(`unclosed block for ${selector}`);
}

function declaration(body: string, property: string): string {
  const m = new RegExp(`(?:^|[;{\\s])${property}:\\s*([^;]+);`).exec(body);
  if (!m) throw new Error(`no ${property} in { ${body.trim()} }`);
  return m[1].trim();
}

type Rgba = [number, number, number, number];
type Theme = Record<string, string>;

function tokens(body: string): Theme {
  const out: Theme = {};
  for (const m of body.matchAll(/--([\w-]+):\s*([^;]+);/g)) out[m[1]] = m[2].trim();
  return out;
}

const light = tokens(block(css, ':root'));
const dark = { ...light, ...tokens(block(block(css, '@media (prefers-color-scheme: dark)'), '  :root')) };

function resolve(value: string, theme: Theme): Rgba {
  const v = value.trim();
  const hex = /^#([0-9a-f]{6})$/i.exec(v);
  if (hex) return [0, 2, 4].map((i) => parseInt(hex[1].slice(i, i + 2), 16)).concat(1) as Rgba;
  const rgba = /^rgba\(\s*([\d.]+)\s*,\s*([\d.]+)\s*,\s*([\d.]+)\s*,\s*([\d.]+)\s*\)$/.exec(v);
  if (rgba) return rgba.slice(1).map(Number) as Rgba;
  const ref = /^var\(--([\w-]+)\)$/.exec(v);
  if (ref && ref[1] in theme) return resolve(theme[ref[1]], theme);
  throw new Error(`cannot resolve colour ${v}`);
}

const over = (top: Rgba, bottom: Rgba): Rgba => {
  const a = top[3];
  return [0, 1, 2].map((i) => top[i] * a + bottom[i] * (1 - a)).concat(1) as Rgba;
};
const channel = (c: number) => {
  const s = c / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
};
const luminance = ([r, g, b]: Rgba) => 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
const contrast = (a: Rgba, b: Rgba) => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};

const mark = block(css, 'mark');

describe('a matched search term is shown by more than colour (issue #286)', () => {
  it('is bold and underlined', () => {
    expect(Number(declaration(mark, 'font-weight'))).toBeGreaterThanOrEqual(600);
    expect(declaration(mark, 'box-shadow')).toMatch(/^inset 0 -2px 0 var\(--mark-line\)$/);
  });

  // Snippets sit on the page (--bg), on a selected list item (--surface), and under the pointer.
  for (const [name, theme] of [['light', light], ['dark', dark]] as const) {
    for (const base of ['bg', 'surface']) {
      for (const hovered of [false, true]) {
        it(`${name} theme, on --${base}${hovered ? ' under the pointer' : ''}`, () => {
          let page = resolve(`var(--${base})`, theme);
          if (hovered) page = over(resolve('var(--hover)', theme), page);
          const background = over(resolve(declaration(mark, 'background'), theme), page);
          const line = resolve('var(--mark-line)', theme);
          const text = resolve(declaration(mark, 'color'), theme);
          expect(contrast(line, background)).toBeGreaterThanOrEqual(3);
          expect(contrast(line, page)).toBeGreaterThanOrEqual(3);
          expect(contrast(text, background)).toBeGreaterThanOrEqual(4.5);
        });
      }
    }
  }
});
