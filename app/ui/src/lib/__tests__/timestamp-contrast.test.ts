import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

// WCAG 1.4.3 (text contrast): the 11 px sentence timestamps of the live screen and of the meeting
// transcript must reach 4.5:1 in both themes. Their colour and opacity are read from the components
// and the theme tokens from app.css, so that a later change to either cannot silently bring back
// the 3.99:1 timestamps (#277).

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
/** `fg` at opacity `p` painted over `bg`. */
const over = (fg: Rgb, p: number, bg: Rgb): Rgb => fg.map((c, i) => c * p + bg[i] * (1 - p)) as Rgb;

/** Declarations of the rule whose selector is exactly `selector`, in the component's style block. */
function rule(source: string, selector: string): string {
  const style = source.slice(source.indexOf('<style'));
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const m = style.match(new RegExp(`^\\s*${escaped}\\s*\\{([^}]*)\\}`, 'm'));
  if (!m) throw new Error(`no rule for ${selector}`);
  return m[1];
}
const colorToken = (body: string) => body.match(/(?:^|;)\s*color:\s*var\(--([\w-]+)\)/)?.[1];
const opacity = (body: string) => Number(body.match(/(?:^|;)\s*opacity:\s*([\d.]+)/)?.[1] ?? 1);

const screens = {
  'live screen': 'routes/Live.svelte',
  'meeting transcript': 'routes/meeting/TranscriptTab.svelte',
};
// The live transcript sits on --surface, the meeting tabs on the content area's --bg.
const backgrounds = ['surface', 'bg'];

describe('sentence timestamp contrast (WCAG 1.4.3)', () => {
  for (const [screen, file] of Object.entries(screens)) {
    const source = readFileSync(join(__dirname, '../..', file), 'utf8');
    const ts = rule(source, '.ts');
    const hovered = rule(source, '.seg:hover .ts');

    it(`${screen}: timestamps use a theme colour, and hovered continuation lines come back fully`, () => {
      expect(colorToken(ts)).toBeTruthy();
      expect(opacity(hovered)).toBe(1);
    });

    for (const [theme, t] of [['light', light], ['dark', dark]] as const) {
      for (const bgName of backgrounds) {
        it(`${screen}, ${theme} theme on --${bgName}: timestamps reach 4.5:1`, () => {
          const bg = rgb(t[bgName]);
          const fg = over(rgb(t[colorToken(ts) ?? '']), opacity(ts), bg);
          expect(contrast(fg, bg)).toBeGreaterThanOrEqual(4.5);
        });
      }
    }
  }
});
