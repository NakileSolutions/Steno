import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { asBlock, everyTheme } from './themeTokens';

// WCAG 1.4.3 (contrast, minimum): the small muted text of the navy sidebar ("RÉCENTES", the relative
// date of a recent meeting, the ⌘1 shortcut hint) and of the first-launch rail (the reassurance note)
// must reach 4.5:1 on every background it is painted on, in both themes (#279). The colours are read
// from app.css and from the components' own rules, and the text colour is composited over each
// background the way the browser does it (alpha over opaque colour).

const read = (file: string) => readFileSync(join(__dirname, file), 'utf8');
const css = read('../../app.css');
const shell = read('../../routes/Shell.svelte');
const onboarding = read('../../routes/Onboarding.svelte');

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
type Rgba = [number, number, number, number];

const hex = (h: string): Rgb => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16)) as Rgb;
const rgba = (m: RegExpMatchArray, from = 1): Rgba => [Number(m[from]), Number(m[from + 1]), Number(m[from + 2]), Number(m[from + 3])];
const RGBA = /rgba\((\d+),\s*(\d+),\s*(\d+),\s*([\d.]+)\)/;

/** Every `--name: <value>;` of a block (values may span several lines). */
function declarations(body: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const m of body.matchAll(/--([\w-]+):\s*([^;]+);/g)) out[m[1]] = m[2].trim();
  return out;
}

// Every theme, light and dark, with its `var()` and `color-mix()` resolved.
const themes = everyTheme().map(([name, t]) => [name, declarations(asBlock(t))] as const);

function token(vars: Record<string, string>, name: string): Rgba {
  const v = vars[name] ?? '';
  if (/^#[0-9a-f]{6}$/i.test(v)) return [...hex(v), 1];
  const m = v.match(RGBA);
  if (!m) throw new Error(`--${name} is not an rgba() or #rrggbb colour`);
  return rgba(m);
}

const channel = (c: number) => {
  const s = c / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
};
const luminance = ([r, g, b]: Rgb) => 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
const contrast = (a: Rgb, b: Rgb) => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};
/** A translucent colour painted over an opaque one. */
const over = ([r, g, b, a]: Rgba, bg: Rgb): Rgb => [r, g, b].map((c, i) => c * a + bg[i] * (1 - a)) as Rgb;

/** The opaque colours the sidebar text can sit on at rest, in one theme. */
function restBackgrounds(vars: Record<string, string>): Record<string, Rgb> {
  const sideBg = vars['side-bg'];
  const stops = [...(sideBg.match(/linear-gradient\(([^)]*)\)/)?.[1] ?? '').matchAll(/#[0-9a-f]{6}/gi)].map((m) => m[0]);
  const glow = sideBg.match(new RegExp(`radial-gradient\\([^,]*,\\s*${RGBA.source}`));
  if (stops.length < 2 || !glow) throw new Error('unexpected --side-bg');
  const out: Record<string, Rgb> = {};
  for (const s of stops) out[`gradient stop ${s}`] = hex(s);
  // Worst case of the indigo glow: its full strength over the lightest (top) stop.
  out[`top stop under the glow`] = over(rgba(glow), hex(stops[0]));
  // Collapsed sidebar: the floating "peek" panel over the content pane or the window background.
  for (const under of ['surface', 'bg']) out[`peek over --${under}`] = over(token(vars, 'peek-bg'), hex(vars[under]));
  return out;
}

/** Colour token of `selector`'s rule in a component's styles. */
function colourOf(source: string, selector: string): string {
  const name = block(source, selector).match(/(?:^|[\s;])color:\s*var\(--([\w-]+)\)/)?.[1];
  if (!name) throw new Error(`no colour token for ${selector}`);
  return name;
}

// The ⌘1…⌘6 hint is only visible on a hovered row: its background is the hover tint, or the selected
// row's tint (its lightest stop) when the hovered row is the current section.
const selectedTint = Math.max(...[...block(shell, '.item.active').matchAll(/rgba\(255,\s*255,\s*255,\s*([\d.]+)\)/g)].map((m) => Number(m[1])));
const hoverBackgrounds = (vars: Record<string, string>) =>
  Object.fromEntries(
    Object.entries(restBackgrounds(vars)).flatMap(([name, bg]) => [
      [`${name}, hovered row`, over(token(vars, 'side-hover'), bg)],
      [`${name}, hovered current row`, over([255, 255, 255, selectedTint], bg)],
    ]),
  ) as Record<string, Rgb>;

const texts: { what: string; source: string; selector: string; backgrounds: (vars: Record<string, string>) => Record<string, Rgb> }[] = [
  { what: 'sidebar "Récentes" label', source: shell, selector: '.side-label', backgrounds: restBackgrounds },
  { what: 'recent meeting date', source: shell, selector: '.when', backgrounds: restBackgrounds },
  { what: 'shortcut hint', source: shell, selector: '.kbd-hint', backgrounds: hoverBackgrounds },
  { what: 'first-launch note', source: onboarding, selector: '.note', backgrounds: restBackgrounds },
];

describe('sidebar muted text contrast (WCAG 1.4.3)', () => {
  it('reads the selected row tint', () => {
    expect(selectedTint).toBeGreaterThan(0);
  });

  for (const { what, source, selector, backgrounds } of texts) {
    for (const [theme, vars] of themes) {
      it(`${what} reaches 4.5:1 in the ${theme} theme`, () => {
        const text = token(vars, colourOf(source, selector));
        for (const [name, bg] of Object.entries(backgrounds(vars))) {
          expect(contrast(over(text, bg), bg), `${selector} on ${name}`).toBeGreaterThanOrEqual(4.5);
        }
      });
    }
  }
});
