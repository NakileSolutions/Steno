import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

// WCAG 1.4.11 (non-text contrast): the unchecked "done" box of an action must keep a 3:1 outline
// against the colours next to it, in both themes, or a low-vision user cannot find where to click
// nor tell open actions from done ones (#281). Two places draw that box: the `.tick` checkbox
// (meeting report, Decisions & actions page, project page) and the fake box ReportTab draws
// before Markdown action items. Colours are read from the sources so a later change to a theme
// token or to those rules cannot silently bring the 1.81:1 outline back.

const css = readFileSync(join(__dirname, '../../app.css'), 'utf8');
const reportTab = readFileSync(join(__dirname, '../../routes/meeting/ReportTab.svelte'), 'utf8');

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

/** RGB plus alpha, channels 0-255, alpha 0-1. */
type Rgba = [number, number, number, number];
type Rgb = [number, number, number];

function tokens(body: string): Record<string, Rgba> {
  const out: Record<string, Rgba> = {};
  for (const m of body.matchAll(/--([\w-]+):\s*#([0-9a-f]{6})\s*;/gi)) {
    out[m[1]] = [...([0, 2, 4].map((i) => parseInt(m[2].slice(i, i + 2), 16)) as Rgb), 1];
  }
  for (const m of body.matchAll(/--([\w-]+):\s*rgba\(\s*(\d+),\s*(\d+),\s*(\d+),\s*([\d.]+)\s*\)\s*;/gi)) {
    out[m[1]] = [Number(m[2]), Number(m[3]), Number(m[4]), Number(m[5])];
  }
  return out;
}

const light = tokens(block(css, ':root'));
const dark = { ...light, ...tokens(block(block(css, '@media (prefers-color-scheme: dark)'), ':root')) };

/** A colour as written in these rules: `var(--x)` or `color-mix(in srgb, var(--x) N%, transparent)`. */
function resolve(value: string, t: Record<string, Rgba>): Rgba {
  const mix = value.match(/^color-mix\(in srgb, var\(--([\w-]+)\) ([\d.]+)%, transparent\)$/);
  if (mix) {
    const [r, g, b, a] = t[mix[1]];
    return [r, g, b, (a * Number(mix[2])) / 100];
  }
  const ref = value.match(/^var\(--([\w-]+)\)$/);
  if (ref) return t[ref[1]];
  throw new Error(`unsupported colour ${value}`);
}

/** `fg` painted over the opaque `bg`, as the browser composites it. */
const over = ([r, g, b, a]: Rgba, bg: Rgb): Rgb => [r, g, b].map((c, i) => c * a + bg[i] * (1 - a)) as Rgb;

const channel = (c: number) => {
  const s = c / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
};
const luminance = ([r, g, b]: Rgb) => 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
const contrast = (a: Rgb, b: Rgb) => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};

const tick = block(css, "input[type='checkbox'].tick");
const tickBorder = tick.match(/border: [\d.]+px solid (.+);/)?.[1];
const tickBackground = tick.match(/background: (var\(--[\w-]+\));/)?.[1];
const tickHover = block(css, "input[type='checkbox'].tick:hover").match(/border-color: (.+?);/)?.[1];
const fakeBox = block(reportTab, '.md-actions :global(.md > ul > li::before)').match(/box-shadow: inset 0 0 0 [\d.]+px (.+);/)?.[1];

describe('action "done" box outline contrast (WCAG 1.4.11)', () => {
  it('finds the outline colours in the sources', () => {
    expect(tickBorder).toBeTruthy();
    expect(tickBackground).toBeTruthy();
    expect(tickHover).toBeTruthy();
    expect(fakeBox).toBeTruthy();
  });

  for (const [theme, t] of [['light', light], ['dark', dark]] as const) {
    // Every list holding these boxes is a `--surface` card; the `.tick` rows highlight on hover
    // (Markdown items do not, so checking them there too is only stricter).
    const surface = over(t.surface, [0, 0, 0]);
    const rows = { surface, 'hovered row': over(t.hover, surface) };

    for (const [rowName, row] of Object.entries(rows)) {
      it(`${theme} theme, ${rowName}: the unchecked .tick outline reaches 3:1 inside and outside`, () => {
        // The border is painted over the box's own background (background-clip: border-box).
        const inside = over(resolve(tickBackground ?? '', t), row);
        const line = over(resolve(tickBorder ?? '', t), inside);
        expect(contrast(line, inside)).toBeGreaterThanOrEqual(3);
        expect(contrast(line, row)).toBeGreaterThanOrEqual(3);
      });

      it(`${theme} theme, ${rowName}: the Markdown action box outline reaches 3:1`, () => {
        // No background of its own: the inset shadow sits on the row.
        const line = over(resolve(fakeBox ?? '', t), row);
        expect(contrast(line, row)).toBeGreaterThanOrEqual(3);
      });
    }

    it(`${theme} theme: the hovered .tick outline reaches 3:1 against the box itself`, () => {
      const inside = over(resolve(tickBackground ?? '', t), surface);
      const line = over(resolve(tickHover ?? '', t), inside);
      expect(contrast(line, inside)).toBeGreaterThanOrEqual(3);
    });
  }
});
