import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { asBlock, everyTheme } from './themeTokens';

// WCAG 1.4.11 (non-text contrast): the selected option of a segmented control (`.seg-ctl`:
// Appearance, Sound feedback, Actions / Decisions) must be marked by something that reaches 3:1
// against the track, in both themes. A lighter pill alone is 1.12:1 (#283). The colours are read
// from app.css itself so that a later change to a theme token or to the rules cannot bring that
// back. Helpers copied from switch-contrast.test.ts.

const css = readFileSync(join(__dirname, '../../app.css'), 'utf8');

/** Body of the block opened at `start` (index of its selector), braces balanced. */
function bodyAt(source: string, start: number, selector: string): string {
  if (start < 0) throw new Error(`no block for ${selector}`);
  let depth = 0;
  for (let i = source.indexOf('{', start); i < source.length; i++) {
    if (source[i] === '{') depth++;
    else if (source[i] === '}' && --depth === 0) return source.slice(source.indexOf('{', start) + 1, i);
  }
  throw new Error(`unclosed block for ${selector}`);
}

/** Body of the first block opened by `selector {`. */
const block = (source: string, selector: string) => bodyAt(source, source.indexOf(`${selector} {`), selector);

/** Bodies of every block opened by `selector {`. */
function blocks(source: string, selector: string): string[] {
  const out: string[] = [];
  for (let i = source.indexOf(`${selector} {`); i >= 0; i = source.indexOf(`${selector} {`, i + 1)) out.push(bodyAt(source, i, selector));
  return out;
}

function tokens(body: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const m of body.matchAll(/--([\w-]+):\s*(#[0-9a-f]{6})\s*;/gi)) out[m[1]] = m[2].toLowerCase();
  return out;
}

const DARK = '@media (prefers-color-scheme: dark)';
const themes = everyTheme().map(([name, t, scheme]) => [name, tokens(asBlock(t)), scheme] as const);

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

const SELECTED = ".seg-ctl button[aria-checked='true']";
const decl = (body: string, prop: string) => body.match(new RegExp(`(?:^|[\\s;{])${prop}:\\s*var\\(--([\\w-]+)\\)`))?.[1];
const ring = (body: string) => body.match(/inset 0 0 0 [\d.]+px var\(--([\w-]+)\)/)?.[1];

const track = decl(block(css, '.seg-ctl'), 'background');
const selectedLight = block(css, SELECTED);
const darkMedia = blocks(css, DARK).find((b) => b.includes(SELECTED)) ?? '';
const selectedDark = darkMedia ? block(darkMedia, SELECTED) : '';

/** The dark override only restates what it changes: fall back to the light rule. */
const pick = (prop: (b: string) => string | undefined) => ({
  light: prop(selectedLight),
  dark: prop(selectedDark) ?? prop(selectedLight),
});
const pill = pick((b) => decl(b, 'background'));
const indicator = pick(ring);
const text = pick((b) => decl(b, 'color'));

describe('segmented control selected state contrast (WCAG 1.4.11)', () => {
  it('marks the selected segment with an inset theme-colour ring', () => {
    expect(track).toBeTruthy();
    expect(indicator.light).toBeTruthy();
    expect(indicator.dark).toBeTruthy();
  });

  for (const [theme, t, scheme] of themes) {
    it(`${theme} theme: the ring reaches 3:1 against the track and the pill`, () => {
      const line = rgb(t[indicator[scheme] ?? '']);
      expect(contrast(line, rgb(t[track ?? '']))).toBeGreaterThanOrEqual(3);
      expect(contrast(line, rgb(t[pill[scheme] ?? '']))).toBeGreaterThanOrEqual(3);
    });

    it(`${theme} theme: the ring is not the colour of the focus outline`, () => {
      expect(t[indicator[scheme] ?? '']).not.toBe(t.focus);
    });

    it(`${theme} theme: the selected label keeps 4.5:1 on its pill`, () => {
      expect(contrast(rgb(t[text[scheme] ?? '']), rgb(t[pill[scheme] ?? '']))).toBeGreaterThanOrEqual(4.5);
    });
  }
});
