import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

// Menu items reset every property (`all: unset`), which also removes the outline. The keyboard
// focus ring must be restored by an explicit `.pop button:focus-visible` rule (WCAG 2.4.7).
describe('Menu keyboard focus', () => {
  it('draws a visible outline on the focused menu item', () => {
    const source = readFileSync(join(__dirname, '../components/Menu.svelte'), 'utf8');
    const rules = [...source.matchAll(/([^{}]+)\{([^}]*)\}/g)];
    const selectorOf = (m: RegExpMatchArray) => m[1].replace(/\/\*[\s\S]*?\*\//g, '').trim();
    const body = rules.find((m) => selectorOf(m) === '.pop button:focus-visible')?.[2] ?? '';
    expect(body).toContain('outline: 2px solid var(--focus)');
  });
});
