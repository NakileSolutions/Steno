import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { APP_ICONS, DEFAULT_APP_ICON, THEME_ICON } from '../appIcons';
import en from '../i18n/en/index';

// App icons (`profile.app_icon`): the same list in the core, the interface and the Tauri app, an
// image for each one but the default (the bundle's own icon), and a nib that stands out from its
// tile: 4.5:1 or more on every part of the gradient, beyond the 3:1 of WCAG 1.4.11.

const root = join(__dirname, '../../../../..');
const variants = join(root, 'app/src-tauri/icons/variants');

type Rgb = [number, number, number];
const hex = (h: string): Rgb => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16)) as Rgb;
const channel = (c: number) => {
  const s = c / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
};
const luminance = ([r, g, b]: Rgb) => 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
const contrast = (a: Rgb, b: Rgb) => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};
const mix = (a: Rgb, b: Rgb, t: number): Rgb => a.map((c, i) => c + (b[i] - c) * t) as Rgb;
/** OKLab coordinates × 100 (Björn Ottosson's matrices). */
const oklab = (rgb: Rgb) => {
  const [r, g, b] = rgb.map(channel);
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
  ].map((v) => v * 100);
};
const deltaE = (a: string, b: string) => Math.hypot(...oklab(hex(a)).map((v, i) => v - oklab(hex(b))[i]));

describe('app icons', () => {
  it('are the same list in the core and the interface: the theme\'s first, then the bundle\'s', () => {
    const core = readFileSync(join(root, 'crates/steno-core/src/settings/mod.rs'), 'utf8');
    const list = core.match(/pub const APP_ICONS: &\[&str\] = &\[([^\]]*)\]/)?.[1];
    expect([...(list ?? '').matchAll(/"([\w-]+)"/g)].map((m) => m[1])).toEqual([THEME_ICON, ...APP_ICONS.map((i) => i.id)]);
    expect(APP_ICONS[0].id).toBe(DEFAULT_APP_ICON);
    expect(new Set(APP_ICONS.map((i) => i.label)).size).toBe(APP_ICONS.length);
  });

  it('have an English name (shown with `t(label)`, which the i18n test cannot see)', () => {
    expect(APP_ICONS.filter((i) => !(i.label in en)).map((i) => i.label)).toEqual([]);
  });

  it('each have a 512 × 512 PNG that the Tauri app embeds, but the default', () => {
    const tauri = readFileSync(join(root, 'app/src-tauri/src/app_icon.rs'), 'utf8');
    for (const icon of APP_ICONS.filter((i) => i.id !== DEFAULT_APP_ICON)) {
      const file = join(variants, `${icon.id}.png`);
      expect(existsSync(file), file).toBe(true);
      const png = readFileSync(file);
      expect(png.subarray(1, 4).toString('latin1')).toBe('PNG');
      // IHDR: width then height, big-endian, right after the chunk type.
      expect([png.readUInt32BE(16), png.readUInt32BE(20)]).toEqual([512, 512]);
      expect(tauri).toContain(`"${icon.id}" => include_bytes!("../icons/variants/${icon.id}.png")`);
    }
  });

  // In a row of small Dock tiles, two icons must not be mistaken for each other: their gradients
  // differ by 7.5 or more on average (OKLab ΔE × 100, about 2 is a just-noticeable difference).
  it('are not too close to one another', () => {
    const close: string[] = [];
    APP_ICONS.forEach((a, i) => {
      for (const b of APP_ICONS.slice(i + 1)) {
        const d = (deltaE(a.top, b.top) + deltaE(a.bottom, b.bottom)) / 2;
        if (d < 7.5) close.push(`${a.id}/${b.id}: ${d.toFixed(1)}`);
      }
    });
    expect(close).toEqual([]);
  });

  for (const icon of APP_ICONS) {
    it(`${icon.id}: the nib reaches 4.5:1 on every part of the tile`, () => {
      const [top, bottom] = [hex(icon.top), hex(icon.bottom)];
      for (let t = 0; t <= 1.0001; t += 0.05) {
        expect(contrast(hex(icon.stroke), mix(top, bottom, t))).toBeGreaterThanOrEqual(4.5);
      }
    });
  }
});
