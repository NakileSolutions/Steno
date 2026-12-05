import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

// WCAG 1.4.3 (contrast, minimum): in the ⌘K palette, the highlighted row's subtitle (meeting date,
// command description) and hint must keep 4.5:1 against the row's tint, in both themes (#278).
// The colours are read from app.css and from the palette's own rules, and composed the way the
// browser paints them: page, then the dialog's dimming backdrop, then the translucent palette
// surface, then the row tint (the backdrop blur and saturation are not modelled). Hovering a row
// makes it the highlighted one (`onpointermove`), so there is no separate hover background; a
// pressed row (`:active`) gets a stronger tint and is checked too.

const css = readFileSync(join(__dirname, '../../app.css'), 'utf8');
const svelte = readFileSync(join(__dirname, '../components/CommandPalette.svelte'), 'utf8');
const style = svelte.slice(svelte.indexOf('<style>'), svelte.indexOf('</style>')).replace(/\/\*[\s\S]*?\*\//g, '');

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

type Rgb = [number, number, number];
type Rgba = { rgb: Rgb; a: number };

const rgb = (hex: string): Rgb => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)) as Rgb;

function color(value: string): Rgba | undefined {
  const hex = value.match(/^#[0-9a-f]{6}$/i);
  if (hex) return { rgb: rgb(value), a: 1 };
  const m = value.match(/^rgba\(\s*(\d+),\s*(\d+),\s*(\d+),\s*([\d.]+)\s*\)$/);
  return m ? { rgb: [Number(m[1]), Number(m[2]), Number(m[3])], a: Number(m[4]) } : undefined;
}

function tokens(body: string): Record<string, Rgba> {
  const out: Record<string, Rgba> = {};
  for (const m of body.matchAll(/--([\w-]+):\s*([^;]+);/g)) {
    const c = color(m[2].trim());
    if (c) out[m[1]] = c;
  }
  return out;
}

const light = tokens(block(css, ':root'));
const dark = { ...light, ...tokens(block(block(css, '@media (prefers-color-scheme: dark)'), ':root')) };

const channel = (c: number) => {
  const s = c / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
};
const luminance = ([r, g, b]: Rgb) => 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
const contrast = (a: Rgb, b: Rgb) => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};
/** `fg` at opacity `p` painted over the opaque `bg`. */
const over = (fg: Rgb, p: number, bg: Rgb): Rgb => fg.map((c, i) => c * p + bg[i] * (1 - p)) as Rgb;

/** The palette's rules, in source order: selector list and declarations. */
const rules = [...style.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((m) => ({
  selectors: m[1].split(',').map((s) => s.trim().replace(/\s+/g, ' ')),
  body: m[2],
}));
const declared = (selector: string, prop: string) =>
  rules
    .filter((r) => r.selectors.includes(selector))
    .map((r) => r.body.match(new RegExp(`(?:^|[;\\s])${prop}:\\s*([^;]+);`))?.[1].trim())
    .filter((v): v is string => !!v)
    .at(-1);
/** The token behind `var(--name)`. */
const varName = (value: string | undefined) => value?.match(/^var\(--([\w-]+)\)$/)?.[1];
/** `color-mix(in srgb, var(--name) p%, transparent)`. */
const mix = (value: string | undefined) => {
  const m = value?.match(/^color-mix\(in srgb, var\(--([\w-]+)\) (\d+)%, transparent\)$/);
  return m ? { name: m[1], p: Number(m[2]) / 100 } : undefined;
};

const ACTIVE = ".opt[aria-selected='true']";
/** Text colour token of `target` inside the highlighted row (its own rule wins, else the base one). */
const activeText = (target: string) =>
  varName(declared(`${ACTIVE} ${target}`, 'color')) ?? varName(declared(target, 'color'));

const backdrop = color(declared('.palette::backdrop', 'background') ?? '');
const surface = mix(declared('.box', 'background'));
const rowTint = varName(declared(ACTIVE, 'background'));
const pressed = mix(declared('.opt:active', 'background'));

// What the dimmed page behind the palette can be: page backgrounds and the surfaces on them.
const behind = ['bg', 'bg-2', 'surface', 'surface-2', 'surface-3'];

describe('⌘K palette: highlighted row text contrast (WCAG 1.4.3)', () => {
  it('reads every colour it composes from the stylesheets', () => {
    expect(backdrop).toBeTruthy();
    expect(surface).toBeTruthy();
    expect(rowTint).toBeTruthy();
    expect(pressed).toBeTruthy();
    expect(activeText('.osub')).toBeTruthy();
    expect(activeText('.hint')).toBeTruthy();
  });

  for (const [theme, t] of [['light', light], ['dark', dark]] as const) {
    for (const page of behind) {
      for (const target of ['.osub', '.hint']) {
        it(`${theme} theme over --${page}: ${target} reaches 4.5:1 on the highlighted and pressed row`, () => {
          const dimmed = over(backdrop!.rgb, backdrop!.a, t[page].rgb);
          const box = over(t[surface!.name].rgb, surface!.p, dimmed);
          const tint = t[rowTint!];
          const highlighted = over(tint.rgb, tint.a, box);
          const press = over(t[pressed!.name].rgb, pressed!.p, box);
          const text = t[activeText(target)!].rgb;
          expect(contrast(text, highlighted)).toBeGreaterThanOrEqual(4.5);
          expect(contrast(text, press)).toBeGreaterThanOrEqual(4.5);
        });
      }
    }
  }
});
