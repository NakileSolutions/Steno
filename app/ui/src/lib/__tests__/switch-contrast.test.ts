import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

// WCAG 1.4.11 (non-text contrast): an "off" switch must keep a 3:1 boundary against the colours
// next to it, in both themes. The colours are read from app.css itself so that a later change to
// a theme token or to the switch rules cannot silently bring the 1.44:1 track back (#280).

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
/** `color-mix(in srgb, fg p%, transparent)` painted over `bg`. */
const over = (fg: Rgb, p: number, bg: Rgb): Rgb => fg.map((c, i) => c * p + bg[i] * (1 - p)) as Rgb;

const offTrack = block(css, "input[type='checkbox'].switch:not(:checked)");
const offKnob = block(css, "input[type='checkbox'].switch:not(:checked)::before");
const ring = (body: string) => body.match(/inset 0 0 0 [\d.]+px var\(--([\w-]+)\)/)?.[1];
const fill = block(css, "input[type='checkbox'].switch").match(/background: color-mix\(in srgb, var\(--([\w-]+)\) (\d+)%, transparent\)/);

// Every surface a switch sits on: settings rows, live screen, meeting tabs, onboarding.
const backgrounds = ['bg', 'bg-2', 'surface', 'surface-2', 'surface-3'];

describe('switch "off" state contrast (WCAG 1.4.11)', () => {
  it('outlines the off track and the off knob with a theme colour', () => {
    expect(ring(offTrack)).toBeTruthy();
    expect(ring(offKnob)).toBeTruthy();
    expect(fill).toBeTruthy();
  });

  for (const [theme, t] of [['light', light], ['dark', dark]] as const) {
    for (const bgName of backgrounds) {
      it(`${theme} theme on --${bgName}: track and knob outlines reach 3:1`, () => {
        const bg = rgb(t[bgName]);
        const trackLine = rgb(t[ring(offTrack) ?? '']);
        const knobLine = rgb(t[ring(offKnob) ?? '']);
        const trackFill = over(rgb(t[fill?.[1] ?? '']), Number(fill?.[2]) / 100, bg);
        expect(contrast(trackLine, bg)).toBeGreaterThanOrEqual(3);
        expect(contrast(knobLine, trackFill)).toBeGreaterThanOrEqual(3);
      });
    }
  }
});
