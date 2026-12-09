import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { contrast, over } from './themeContrast';
import { everyTheme, parseColour, resolve, type Rgba } from './themeTokens';

// WCAG 1.4.3 and 1.4.11 on the first-launch rail: the current step's number (11 px text) must
// reach 4.5:1 on its filled circle, its label 4.5:1 on the selected row, and a done step's check
// 3:1 on its tinted circle, in every theme and appearance. White on the circle was 3.2:1. The
// steps still to come are disabled buttons (WCAG exempts inactive controls).

const onboarding = readFileSync(join(__dirname, '../../routes/Onboarding.svelte'), 'utf8');

/** Value of `prop` in the rule opened by `selector {`. */
function rule(selector: string, prop: string): string {
  const start = onboarding.indexOf(`${selector} {`);
  if (start < 0) throw new Error(`no rule ${selector}`);
  const body = onboarding.slice(onboarding.indexOf('{', start) + 1, onboarding.indexOf('}', start));
  const value = body.match(new RegExp(`(?:^|[\\s;])${prop}:\\s*([^;]+);`))?.[1].trim();
  if (!value) throw new Error(`no ${prop} in ${selector}`);
  return value;
}

const colour = (value: string, tokens: Record<string, string>): Rgba => {
  const c = parseColour(resolve(value, tokens));
  if (!c) throw new Error(`not a colour: ${value}`);
  return c;
};
/** The opaque stops of the sidebar gradient the rail is painted on. */
const railStops = (tokens: Record<string, string>) =>
  [...(tokens['side-bg'].match(/linear-gradient\(([^)]*)\)/)?.[1] ?? '').matchAll(/#[0-9a-f]{6}/gi)].map((m) => parseColour(m[0]) as Rgba);

describe('first-launch steps contrast', () => {
  for (const [theme, tokens] of everyTheme()) {
    it(`${theme}: the current step's number reaches 4.5:1 on its circle`, () => {
      const circle = colour(rule('.cur .num', 'background'), tokens);
      expect(circle[3]).toBe(1);
      expect(contrast(colour(rule('.cur .num', 'color'), tokens), circle)).toBeGreaterThanOrEqual(4.5);
    });

    it(`${theme}: the current step's label reaches 4.5:1 on its row`, () => {
      const text = colour(rule('.steps .cur button', 'color'), tokens);
      const row = colour(rule('.steps .cur button', 'background'), tokens);
      for (const stop of railStops(tokens)) {
        const bg = over(row, stop);
        expect(contrast(over(text, bg), bg)).toBeGreaterThanOrEqual(4.5);
      }
    });

    it(`${theme}: a done step's check reaches 3:1 on its circle`, () => {
      const icon = colour(rule('.done .num', 'color'), tokens);
      const circle = colour(rule('.done .num', 'background'), tokens);
      for (const stop of railStops(tokens)) {
        const bg = over(circle, stop);
        expect(contrast(over(icon, bg), bg)).toBeGreaterThanOrEqual(3);
      }
    });
  }
});
