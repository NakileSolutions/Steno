import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import Logo from '../Logo.svelte';

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
});
afterEach(() => {
  if (component) unmount(component);
  component = null;
  target.remove();
});

describe('Logo (issue #302)', () => {
  for (const tile of [false, true]) {
    it(`is hidden from assistive technology by default${tile ? ' (app tile)' : ''}`, () => {
      component = mount(Logo, { target, props: { tile } });
      flushSync();
      const svg = target.querySelector('svg')!;
      expect(svg.getAttribute('aria-hidden')).toBe('true');
      expect(svg.hasAttribute('role')).toBe(false);
      expect(svg.hasAttribute('aria-label')).toBe(false);
    });
  }

  it('is an image named by its title where it stands alone', () => {
    component = mount(Logo, { target, props: { title: 'Sténo' } });
    flushSync();
    const svg = target.querySelector('svg')!;
    expect(svg.getAttribute('role')).toBe('img');
    expect(svg.getAttribute('aria-label')).toBe('Sténo');
    expect(svg.hasAttribute('aria-hidden')).toBe(false);
  });
});
