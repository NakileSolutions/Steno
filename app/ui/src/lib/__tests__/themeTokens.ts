// Colour themes (`profile.color_theme`) as the browser paints them, for the contrast tests: the
// tokens of app.css for each theme and appearance (the default `:root`, the default dark block,
// then the theme's own blocks), with `var()` and `color-mix(in srgb, …)` resolved; and every
// colour the interface's styles paint (app.css rules and each component's <style>).
// Erasable TypeScript only, without Vite: the palette script imports it with Node's type stripping.

import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join } from 'node:path';

export const SRC = join(import.meta.dirname, '..', '..');
const stripComments = (s: string) => s.replace(/\/\*[\s\S]*?\*\//g, '');
export const css = stripComments(readFileSync(join(SRC, 'app.css'), 'utf8'));

/** Bodies of every block opened by `selector {` in `source`, braces balanced. */
export function blocks(source: string, selector: string): string[] {
  const out: string[] = [];
  let from = 0;
  for (;;) {
    const start = source.indexOf(`${selector} {`, from);
    if (start < 0) return out;
    const open = source.indexOf('{', start);
    let depth = 0;
    let end = -1;
    for (let i = open; i < source.length; i++) {
      if (source[i] === '{') depth++;
      else if (source[i] === '}' && --depth === 0) {
        end = i;
        break;
      }
    }
    if (end < 0) throw new Error(`unclosed block for ${selector}`);
    out.push(source.slice(open + 1, end));
    from = end;
  }
}

export function block(source: string, selector: string): string {
  const found = blocks(source, selector)[0];
  if (found === undefined) throw new Error(`no block for ${selector}`);
  return found;
}

/** Every `--name: value;` of a block. */
export function declarations(body: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const m of body.matchAll(/--([\w-]+):\s*([^;]+);/g)) out[m[1]] = m[2].trim().replace(/\s+/g, ' ');
  return out;
}

export type Scheme = 'light' | 'dark';
const darkMedia = blocks(css, '@media (prefers-color-scheme: dark)');
const selectorOf = (theme: string) => `:root[data-theme='${theme}']`;

/** The default theme: plain `:root`, no `data-theme`. */
export const DEFAULT_THEME = 'steno';
/** The themes that have their own blocks. */
export const themeIds: string[] = [...css.matchAll(/^:root\[data-theme='([\w-]+)'\] \{/gm)].map((m) => m[1]);

/** The declarations of `theme`'s own block in `scheme` (none for the default). */
export function ownTokens(theme: string, scheme: Scheme): Record<string, string> {
  if (theme === DEFAULT_THEME) return {};
  if (scheme === 'light') {
    const top = css.split('\n').filter((l) => l.startsWith(`${selectorOf(theme)} {`));
    if (top.length !== 1) throw new Error(`${top.length} top-level blocks for ${theme}`);
    return declarations(block(css, selectorOf(theme)));
  }
  const found = darkMedia.flatMap((m) => blocks(m, selectorOf(theme)));
  if (found.length !== 1) throw new Error(`${found.length} dark blocks for ${theme}`);
  return declarations(found[0]);
}

/** The default tokens of `scheme`, as written. */
export function defaultTokens(scheme: Scheme): Record<string, string> {
  const light = declarations(block(css, ':root'));
  if (scheme === 'light') return light;
  const dark = darkMedia.map((m) => blocks(m, ':root')).find((b) => b.length > 0);
  if (!dark) throw new Error('no dark :root block');
  return { ...light, ...declarations(dark[0]) };
}

/** Every token as written for `theme` in `scheme`, before resolution. */
export function rawTokens(theme: string, scheme: Scheme): Record<string, string> {
  return { ...defaultTokens(scheme), ...ownTokens(theme, 'light'), ...(scheme === 'dark' ? ownTokens(theme, 'dark') : {}) };
}

export type Rgba = [number, number, number, number];

/** A colour written as `#rgb`, `#rrggbb`, `rgb()`, `rgba()`, `white`, `black` or `transparent`. */
export function parseColour(value: string): Rgba | undefined {
  const v = value.trim().toLowerCase();
  if (v === 'white') return [255, 255, 255, 1];
  if (v === 'black') return [0, 0, 0, 1];
  if (v === 'transparent') return [0, 0, 0, 0];
  let m = v.match(/^#([0-9a-f]{3})$/);
  if (m) return [...[...m[1]].map((c) => parseInt(c + c, 16)), 1] as Rgba;
  m = v.match(/^#([0-9a-f]{6})$/);
  if (m) return [parseInt(m[1].slice(0, 2), 16), parseInt(m[1].slice(2, 4), 16), parseInt(m[1].slice(4, 6), 16), 1];
  m = v.match(/^rgba?\(\s*(\d+),\s*(\d+),\s*(\d+)(?:,\s*([\d.]+))?\s*\)$/);
  if (m) return [Number(m[1]), Number(m[2]), Number(m[3]), m[4] === undefined ? 1 : Number(m[4])];
  return undefined;
}

export const formatColour = ([r, g, b, a]: Rgba) =>
  a >= 1 ? `#${[r, g, b].map((c) => Math.round(c).toString(16).padStart(2, '0')).join('')}` : `rgba(${[r, g, b].map(Math.round).join(', ')}, ${+a.toFixed(4)})`;

/** `color-mix(in srgb, A p%, B)`, premultiplied as browsers do. */
function mixColours(a: Rgba, p: number, b: Rgba): Rgba {
  const alpha = a[3] * p + b[3] * (1 - p);
  if (alpha === 0) return [0, 0, 0, 0];
  const ch = (i: number) => (a[i] * a[3] * p + b[i] * b[3] * (1 - p)) / alpha;
  return [ch(0), ch(1), ch(2), alpha];
}

/** `value` with every `var(--x)` replaced by `tokens`, then every `color-mix(in srgb, …)` computed. */
export function resolve(value: string, tokens: Record<string, string>, depth = 0): string {
  if (depth > 10) throw new Error(`var() loop in ${value}`);
  let out = value.replace(/var\(--([\w-]+)\)/g, (_, name: string) => {
    if (tokens[name] === undefined) throw new Error(`no --${name}`);
    return resolve(tokens[name], tokens, depth + 1);
  });
  const MIX = /color-mix\(in srgb,\s*([^,()]+(?:\([^()]*\))?)\s+(\d+(?:\.\d+)?)%,\s*([^,()]+(?:\([^()]*\))?)\s*\)/;
  for (let m = out.match(MIX); m; m = out.match(MIX)) {
    const a = parseColour(m[1]);
    const b = parseColour(m[3]);
    if (!a || !b) break;
    out = out.replace(m[0], formatColour(mixColours(a, Number(m[2]) / 100, b)));
  }
  return out;
}

/** Every token of `theme` in `scheme`, resolved. */
export function themeTokens(theme: string, scheme: Scheme): Record<string, string> {
  return resolveAll(rawTokens(theme, scheme));
}

export function resolveAll(raw: Record<string, string>): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(raw)) {
    try {
      out[k] = resolve(v, raw);
    } catch {
      out[k] = v;
    }
  }
  return out;
}

/** `[label, tokens, appearance]` for every theme (the default first) in both appearances. */
export function everyTheme(): [string, Record<string, string>, Scheme][] {
  return [DEFAULT_THEME, ...themeIds].flatMap((t) =>
    (['light', 'dark'] as const).map((s) => [`${t} ${s}`, themeTokens(t, s), s] as [string, Record<string, string>, Scheme]),
  );
}

/** Resolved tokens written back as a CSS block body, for tests that parse one. */
export const asBlock = (tokens: Record<string, string>) => Object.entries(tokens).map(([k, v]) => `--${k}: ${v};`).join('\n');

/** The interface's style sources: app.css outside its token blocks, and each component's <style>. */
export function styleSources(): { file: string; css: string }[] {
  const out: { file: string; css: string }[] = [];
  const walk = (dir: string) => {
    for (const f of readdirSync(dir)) {
      const p = join(dir, f);
      if (statSync(p).isDirectory()) {
        if (f !== '__tests__') walk(p);
      } else if (f.endsWith('.svelte')) {
        const s = readFileSync(p, 'utf8');
        const style = s.match(/<style[^>]*>([\s\S]*?)<\/style>/)?.[1];
        if (style) out.push({ file: p.slice(SRC.length + 1), css: stripComments(style) });
      }
    }
  };
  walk(SRC);
  // app.css rules, without the custom properties (the tokens themselves) and without the fake
  // desktop drawn under the menu bar panel in a browser (outside the app, under no text).
  const desktop = /html\.tray:not\(\.native-vibrancy\),\s*html\.tray:not\(\.native-vibrancy\) body \{[^}]*\}/g;
  out.push({ file: 'app.css', css: css.replace(desktop, '').replace(/--[\w-]+:\s*[^;]+;/g, '') });
  return out;
}

/** Where a colour is painted: as a foreground (text, border, outline, ring, icon) or as a background. */
export type Role = 'fg' | 'bg';
const FG_PROPS = /^(color|border(-[\w-]+)?|outline(-color)?|fill|stroke|caret-color|text-decoration(-color)?|box-shadow|column-rule(-color)?)$/;
const BG_PROPS = /^background(-color|-image)?$/;

/** Every colour expression painted by the styles (`#hex`, `rgba()`, `color-mix(…)`, `var(--x)`),
 *  once per role. The island and the toasts keep their own fixed colours: included, they only
 *  pair with themed colours, which is what the theme tests check. An ink (text, icon, inset line)
 *  that every rule declaring it paints on that rule's own background has `on`: those backgrounds. */
export function paintedExpressions(): { expr: string; role: Role; on?: string[] }[] {
  const found = new Map<string, { expr: string; role: Role; on?: string[] }>();
  /** Inks seen in a rule without a background of its own: paired with every background. */
  const loose = new Set<string>();
  const EXPR = /color-mix\(in srgb,[^;{}]*?%,\s*(?:var\(--[\w-]+\)|#[0-9a-fA-F]{3,6}|rgba?\([^)]*\)|transparent|white|black)\s*\)|rgba?\([^)]*\)|#[0-9a-fA-F]{6}\b|#[0-9a-fA-F]{3}\b|var\(--[\w-]+\)/g;
  const INK = /^(color|fill|stroke|caret-color|text-decoration(-color)?)$/;
  const exprs = (value: string) => [...value.matchAll(EXPR)].map((m) => m[0].replace(/\s+/g, ' '));
  for (const { css: source } of styleSources()) {
    // Not inside url(…) (inline SVG data). Innermost blocks: one rule's declarations each.
    const clean = source.replace(/url\([^)]*\)/g, '');
    for (const rule of clean.matchAll(/\{([^{}]*)\}/g)) {
      const decls = [...rule[1].matchAll(/(?:^|[;\s])([a-z-]+)\s*:\s*([^;{}]+)/g)].map((d) => [d[1], d[2]] as const);
      const backgrounds = decls.filter(([prop]) => BG_PROPS.test(prop)).flatMap(([, value]) => exprs(value));
      for (const [prop, value] of decls) {
        const role: Role | undefined = FG_PROPS.test(prop) ? 'fg' : BG_PROPS.test(prop) ? 'bg' : undefined;
        if (!role) continue;
        const ink = role === 'fg' && (INK.test(prop) || (prop === 'box-shadow' && /\binset\b/.test(value) && !/,/.test(value)));
        for (const expr of exprs(value)) {
          const key = `${role} ${expr}`;
          const entry = found.get(key) ?? { expr, role };
          found.set(key, entry);
          if (role === 'bg') continue;
          if (!ink || backgrounds.length === 0) {
            loose.add(key);
            continue;
          }
          entry.on = [...new Set([...(entry.on ?? []), ...backgrounds])];
        }
      }
    }
  }
  for (const key of loose) delete found.get(key)?.on;
  return [...found.values()];
}
