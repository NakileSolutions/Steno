import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

// WCAG 1.4.3 (contrast, minimum): the red, green and orange status labels ("Direct", "Écoute",
// "Vérifié", "Supposé", "Confidentielle", "Erreur", an overdue date…) are 11-13 px text drawn on a
// light tint of their own colour, so they need 4.5:1 against that tint, composited over every
// surface they sit on, in both themes (#274). Colours and rules are read from the sources so that a
// later change to a token or to one of these rules cannot silently bring the 3.55:1 "Direct" back.

const SRC = join(__dirname, '../..');
const read = (file: string) => readFileSync(join(SRC, file), 'utf8');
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

type Rgb = [number, number, number];
type Paint = { rgb: Rgb; alpha: number };

/** `--name: #rrggbb;` and `--name: rgba(r, g, b, a);` declarations of a block. */
function tokens(body: string): Record<string, Paint> {
  const out: Record<string, Paint> = {};
  for (const m of body.matchAll(/--([\w-]+):\s*#([0-9a-f]{6})\s*;/gi)) {
    out[m[1]] = { rgb: [0, 2, 4].map((i) => parseInt(m[2].slice(i, i + 2), 16)) as Rgb, alpha: 1 };
  }
  for (const m of body.matchAll(/--([\w-]+):\s*rgba\(\s*(\d+),\s*(\d+),\s*(\d+),\s*([\d.]+)\s*\)\s*;/gi)) {
    out[m[1]] = { rgb: [Number(m[2]), Number(m[3]), Number(m[4])], alpha: Number(m[5]) };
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
/** `fg` painted with opacity `a` over the opaque `bg`, as the browser composites it. */
const over = (fg: Rgb, a: number, bg: Rgb): Rgb => fg.map((c, i) => c * a + bg[i] * (1 - a)) as Rgb;

type Theme = Record<string, Paint>;
function paint(t: Theme, name: string): Paint {
  const p = t[name];
  if (!p) throw new Error(`no colour token --${name}`);
  return p;
}
/** An opaque base token, then translucent layers on top: `{ token }` or `{ token, mix }` for
 *  `color-mix(in srgb, var(--token) mix%, transparent)`. */
type Layer = { token: string; mix?: number };
function surface(t: Theme, base: string, layers: Layer[]): Rgb {
  let out = paint(t, base).rgb;
  for (const l of layers) {
    const p = paint(t, l.token);
    out = over(p.rgb, l.mix ?? p.alpha, out);
  }
  return out;
}

/** Peak of the red glow behind the live screen's header while listening. */
const liveGlow = Number(block(read('routes/Live.svelte'), '.lbar.rec').match(/color-mix\(in srgb, var\(--live\) (\d+)%, transparent\)/)?.[1]) / 100;

type Background = { name: string; base: string; layers: Layer[] };
const BG: Record<string, Background> = {
  bg: { name: '--bg', base: 'bg', layers: [] },
  bgHover: { name: '--bg + --hover', base: 'bg', layers: [{ token: 'hover' }] },
  surface: { name: '--surface', base: 'surface', layers: [] },
  surfaceHover: { name: '--surface + --hover', base: 'surface', layers: [{ token: 'hover' }] },
  agentCard: { name: '--surface + --accent-soft', base: 'surface', layers: [{ token: 'accent-soft' }] },
  liveHeader: { name: `--surface + --live ${liveGlow * 100}%`, base: 'surface', layers: [{ token: 'live', mix: liveGlow }] },
};

/** A status label: the rule that colours it and every background it is shown on. */
type Label = { file: string; selector: string; what: string; on: Background[] };
const labels: Label[] = [
  // Meeting list (on --bg, hovered), meeting header (--surface), settings titles (--bg), requests.
  { file: 'app.css', selector: '.badge.live', what: '"Direct" / "En direct"', on: [BG.bg, BG.bgHover, BG.surface] },
  { file: 'app.css', selector: '.badge.err', what: 'request "Erreur", permission "Introuvable"', on: [BG.bg, BG.bgHover, BG.surface] },
  // Also on the selected agent card of the settings (accent tint).
  { file: 'app.css', selector: '.badge.ok', what: '"Vérifié", "Supporté", "Terminée"', on: [BG.bg, BG.bgHover, BG.surface, BG.agentCard] },
  { file: 'app.css', selector: '.badge.warn', what: '"Supposé", "Confidentielle", "Expérimental"', on: [BG.bg, BG.bgHover, BG.surface, BG.agentCard] },
  { file: 'routes/Live.svelte', selector: '.st.listening', what: 'live screen "ÉCOUTE"', on: [BG.surface, BG.liveHeader] },
  { file: 'routes/Live.svelte', selector: '.st.paused', what: 'live screen "EN PAUSE"', on: [BG.surface] },
  // The menu bar panel is translucent; --bg is its opaque colour (see the PR for the mock desktop).
  { file: 'routes/Tray.svelte', selector: '.state.listening', what: 'menu bar "Écoute"', on: [BG.bg, BG.surface] },
  { file: 'routes/Actions.svelte', selector: '.due.late', what: 'overdue date (actions)', on: [BG.surface, BG.surfaceHover] },
  { file: 'routes/ProjectDetail.svelte', selector: '.due.late', what: 'overdue date (project)', on: [BG.surface, BG.surfaceHover] },
  { file: 'routes/Meetings.svelte', selector: '.pill.err', what: 'meeting list "Erreur"', on: [BG.bg, BG.bgHover, BG.surface] },
  { file: 'routes/meeting/ReportTab.svelte', selector: '.old', what: '"Ancienne version"', on: [BG.surface] },
  { file: 'routes/meeting/ReportTab.svelte', selector: '.quota', what: 'agent quota notice', on: [BG.surface] },
  { file: 'routes/meeting/ReportTab.svelte', selector: '.failed', what: 'summary failure notice', on: [BG.surface] },
  { file: 'routes/settings/WakeTest.svelte', selector: '.rec', what: 'wake word test "Écoute… parlez maintenant"', on: [BG.surface] },
];

/** The `<style>` part of a component, or the whole stylesheet. */
const styles = (file: string) => {
  const src = read(file);
  return file.endsWith('.svelte') ? src.slice(src.indexOf('<style>')) : src;
};
const colourOf = (body: string) => body.match(/(?:^|[\s;{])color:\s*var\(--([\w-]+)\)/)?.[1];
const tintOf = (body: string) => body.match(/background:\s*var\(--([\w-]+)\)/)?.[1];

describe('status label contrast (WCAG 1.4.3)', () => {
  for (const l of labels) {
    const body = block(styles(l.file), l.selector);
    it(`${l.file} ${l.selector} sets a text colour`, () => {
      expect(colourOf(body)).toBeTruthy();
    });
    for (const [theme, t] of [['light', light], ['dark', dark]] as const) {
      for (const bg of l.on) {
        it(`${theme} theme: ${l.what} (${l.selector}) on ${bg.name} reaches 4.5:1`, () => {
          const tint = tintOf(body);
          const back = surface(t, bg.base, tint ? [...bg.layers, { token: tint }] : bg.layers);
          const text = paint(t, colourOf(body) ?? '').rgb;
          expect(contrast(text, back)).toBeGreaterThanOrEqual(4.5);
        });
      }
    }
  }

  // Dots, icons and the live screen's glow keep the brighter status colours (non-text, 3:1).
  it('keeps the status colours of dots and icons unchanged', () => {
    expect(block(css, '.dot.live')).toMatch(/var\(--live\)/);
    expect(block(css, '.dot.paused')).toMatch(/var\(--warn\)/);
  });
});
