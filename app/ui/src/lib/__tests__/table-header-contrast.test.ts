import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

// WCAG 1.4.3 (contrast, minimum): table column headers are 11 px text, so they need 4.5:1 against
// their own background, in both themes. The colours are read from app.css and from the component
// styles themselves so that a later change to a theme token or to a `th` rule cannot silently
// bring the 4.35:1 headers back (#297).

const src = join(__dirname, '../..');
const read = (path: string) => readFileSync(join(src, path), 'utf8');
const css = read('app.css');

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

/** Theme token named by `property: var(--token)` in a rule body. */
const token = (body: string, property: string) => body.match(new RegExp(`(?:^|[;{\\s])${property}:\\s*var\\(--([\\w-]+)\\)`))?.[1];

// Every table in the interface: Markdown tables (reports, answers) and the Settings connectors table.
const headers = [
  { name: 'Markdown table', rule: block(read('lib/components/Markdown.svelte'), '.md :global(th)') },
  { name: 'Settings connectors table', rule: block(read('routes/settings/ConnectorsSection.svelte'), '  th') },
];

describe('table header contrast (WCAG 1.4.3)', () => {
  for (const { name, rule } of headers) {
    it(`${name}: the header colours are theme tokens`, () => {
      expect(token(rule, 'color')).toBeTruthy();
      expect(token(rule, 'background')).toBeTruthy();
    });

    for (const [theme, t] of [['light', light], ['dark', dark]] as const) {
      it(`${name}, ${theme} theme: header text reaches 4.5:1 on its background`, () => {
        const fg = rgb(t[token(rule, 'color') ?? '']);
        const bg = rgb(t[token(rule, 'background') ?? '']);
        expect(contrast(fg, bg)).toBeGreaterThanOrEqual(4.5);
      });
    }
  }
});
