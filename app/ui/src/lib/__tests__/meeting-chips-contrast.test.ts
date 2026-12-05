import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

// WCAG 1.4.3 (contrast, minimum): the small 11 px chips of the meeting and project screens (tab
// counters, report counters, the "Privé" and "Demande" chips of the transcript) and the small
// table headers drawn the same way must reach 4.5:1 in both themes (#275). The colours are read
// from app.css and from the components' own style rules, and translucent backgrounds are painted
// over what lies beneath them, as the browser does.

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

/** Body of the rule whose selector is exactly `selector`, at the start of a line of the file's `<style>`. */
function rule(file: string, selector: string): string {
  const source = read(file);
  const style = source.slice(source.indexOf('<style>'));
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const m = new RegExp(`^[ \\t]*${escaped} \\{`, 'm').exec(style);
  if (!m) throw new Error(`no rule ${selector} in ${file}`);
  return block(style.slice(m.index), selector);
}

function declaration(body: string, property: string): string {
  const m = new RegExp(`(?:^|[;{\\s])${property}:\\s*([^;]+);`).exec(body);
  if (!m) throw new Error(`no ${property} in { ${body.trim()} }`);
  return m[1].trim();
}

type Rgba = [number, number, number, number];

function parseColour(value: string): Rgba | undefined {
  const hex = /^#([0-9a-f]{6})$/i.exec(value);
  if (hex) return [0, 2, 4].map((i) => parseInt(hex[1].slice(i, i + 2), 16)).concat(1) as Rgba;
  const rgba = /^rgba\(\s*([\d.]+)\s*,\s*([\d.]+)\s*,\s*([\d.]+)\s*,\s*([\d.]+)\s*\)$/.exec(value);
  if (rgba) return rgba.slice(1).map(Number) as Rgba;
  return undefined;
}

function tokens(body: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const m of body.matchAll(/--([\w-]+):\s*([^;]+);/g)) out[m[1]] = m[2].trim();
  return out;
}

const light = tokens(block(css, ':root'));
const dark = { ...light, ...tokens(block(block(css, '@media (prefers-color-scheme: dark)'), ':root')) };
type Theme = Record<string, string>;

/** Resolves a colour value: a hex or rgba literal, `var(--token)`, or `color-mix(in srgb, A p%, B)`. */
function resolve(value: string, theme: Theme): Rgba {
  const v = value.trim();
  const literal = parseColour(v);
  if (literal) return literal;
  const ref = /^var\(--([\w-]+)\)$/.exec(v);
  if (ref) {
    if (!(ref[1] in theme)) throw new Error(`unknown token --${ref[1]}`);
    return resolve(theme[ref[1]], theme);
  }
  const mix = /^color-mix\(in srgb,\s*(.+?)\s+([\d.]+)%,\s*(.+)\)$/.exec(v);
  if (mix) {
    const p = Number(mix[2]) / 100;
    const a = resolve(mix[1], theme);
    const b = resolve(mix[3], theme);
    return a.map((c, i) => c * p + b[i] * (1 - p)) as Rgba;
  }
  throw new Error(`cannot resolve colour ${v}`);
}

/** Paints `top` (possibly translucent) over an opaque `bottom`. */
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

interface Chip {
  name: string;
  file: string;
  selector: string;
  /** Rules whose backgrounds lie beneath the chip, bottom first (above the content's `--bg`). */
  beneath?: { file: string; selector: string }[];
}

// The main content area (Shell.svelte) is painted with --bg; the meeting and project screens add no
// background of their own under these chips.
const chips: Chip[] = [
  { name: 'meeting tab counter', file: 'routes/MeetingDetail.svelte', selector: '.cnt' },
  { name: 'meeting selected tab counter', file: 'routes/MeetingDetail.svelte', selector: ".tabs button[aria-selected='true'] .cnt" },
  { name: 'project tab counter', file: 'routes/ProjectDetail.svelte', selector: '.cnt' },
  { name: 'project selected tab counter', file: 'routes/ProjectDetail.svelte', selector: ".tabs button[aria-selected='true'] .cnt" },
  { name: 'report block counter', file: 'routes/meeting/ReportTab.svelte', selector: '.bc' },
  { name: 'transcript "Privé" chip', file: 'routes/meeting/TranscriptTab.svelte', selector: '.priv' },
  {
    name: 'transcript "Demande" chip',
    file: 'routes/meeting/TranscriptTab.svelte',
    selector: '.cmd',
    beneath: [{ file: 'routes/meeting/TranscriptTab.svelte', selector: '.seg.cmdseg .text' }],
  },
  { name: 'Markdown table header', file: 'lib/components/Markdown.svelte', selector: '.md :global(th)' },
  { name: 'connectors table header', file: 'routes/settings/ConnectorsSection.svelte', selector: 'th' },
];

describe('small chips of the meeting screen reach 4.5:1 (WCAG 1.4.3)', () => {
  for (const [themeName, theme] of [['light', light], ['dark', dark]] as const) {
    for (const chip of chips) {
      it(`${themeName} theme: ${chip.name}`, () => {
        const body = rule(chip.file, chip.selector);
        let bg = resolve('var(--bg)', theme);
        for (const layer of chip.beneath ?? []) bg = over(resolve(declaration(rule(layer.file, layer.selector), 'background'), theme), bg);
        bg = over(resolve(declaration(body, 'background'), theme), bg);
        const fg = over(resolve(declaration(body, 'color'), theme), bg);
        expect(contrast(fg, bg)).toBeGreaterThanOrEqual(4.5);
      });
    }
  }
});
