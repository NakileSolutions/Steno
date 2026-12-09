// Sténo's logo and the app icons (`profile.app_icon`). The logo is a pen nib drawn as a line with a
// sound wave in its middle (after assets/logo.jpg). `Logo.svelte` draws it, and
// `app/ui/scripts/app-icons.mjs` renders each icon to `app/src-tauri/icons/variants/<id>.png`, the
// images the app puts in the Dock (macOS) or on its windows (Linux). The ids match `APP_ICONS` in
// `crates/steno-core/src/settings/mod.rs`. Erasable TypeScript only: the script imports this file
// with Node's type stripping.

/** The nib, in a 100 × 100 box: outline, slit, breather hole, wave. */
export const NIB_PATHS = [
  'M50 20.4 L68.5 51.8 C64 58 59.5 68 59.5 79.7 L40.5 79.7 C40.5 68 36 58 31.5 51.8 Z',
  'M50 20.4 V47.9 M50 52.6 V69.4',
  'M38.5 48.4 V53.8 M41.8 43.7 V58.5 M45.2 38 V64.2 M54.8 38 V64.2 M58.2 43.7 V58.5 M61.5 48.4 V53.8',
] as const;
export const NIB_HOLE = { cx: 50, cy: 50.25, r: 2.35 } as const;
/** Stroke width of the nib on an icon tile, in the 100 × 100 box. */
export const TILE_STROKE = 1.4;

export type AppIcon =
  | 'classic' | 'paper' | 'ocean' | 'lagoon' | 'forest' | 'olive' | 'sand' | 'terracotta' | 'peony' | 'dusk'
  | 'amethyst' | 'graphite' | 'midnight';
/** What `profile.app_icon` holds: an icon, or `theme` for the colour theme's own. */
export type AppIconChoice = 'theme' | AppIcon;
export const THEME_ICON: AppIconChoice = 'theme';

export interface AppIconStyle {
  id: AppIcon;
  /** French name (`t(label)` translates it). */
  label: string;
  /** Tile gradient, top to bottom. */
  top: string;
  bottom: string;
  /** Colour of the nib: 4.5:1 or more against every part of the tile (`app-icons.test.ts`). */
  stroke: string;
  /** Hairline around a light tile, so it keeps its shape on a light Dock or desktop. */
  edge?: string;
}

/** Each icon, the app bundle's own first. */
export const APP_ICONS: readonly AppIconStyle[] = [
  { id: 'classic', label: 'Sténo', top: '#2b3140', bottom: '#1c202b', stroke: '#f1f0ec' },
  { id: 'paper', label: 'Papier', top: '#fbf9f4', bottom: '#e9e5db', stroke: '#1f2433', edge: '#cfc9bc' },
  { id: 'ocean', label: 'Océan', top: '#1f6396', bottom: '#103e66', stroke: '#f1f0ec' },
  { id: 'lagoon', label: 'Lagon', top: '#167370', bottom: '#0b4847', stroke: '#f1f0ec' },
  { id: 'forest', label: 'Forêt', top: '#2c7a32', bottom: '#14481a', stroke: '#f1f0ec' },
  { id: 'olive', label: 'Olive', top: '#76701c', bottom: '#4a4510', stroke: '#f7f5e6' },
  { id: 'sand', label: 'Sable', top: '#80655a', bottom: '#4c3830', stroke: '#fbf3ec' },
  { id: 'terracotta', label: 'Terre cuite', top: '#b0503a', bottom: '#7c3322', stroke: '#fbf3ec' },
  { id: 'peony', label: 'Pivoine', top: '#b13d6c', bottom: '#7a2048', stroke: '#fdf1f5' },
  { id: 'dusk', label: 'Crépuscule', top: '#b04a6a', bottom: '#29295e', stroke: '#fdf1f5' },
  { id: 'amethyst', label: 'Améthyste', top: '#6d43a0', bottom: '#43266c', stroke: '#f1f0ec' },
  { id: 'graphite', label: 'Graphite', top: '#56575a', bottom: '#1c1c1d', stroke: '#e9e9e6' },
  { id: 'midnight', label: 'Minuit', top: '#0c0c0d', bottom: '#000000', stroke: '#ffffff', edge: '#3d3d42' },
];

/** The bundle's own icon: never rendered, the app shows it as it is. */
export const DEFAULT_APP_ICON: AppIcon = 'classic';

/** The style of icon `id` (an unknown one: the default). */
export function appIconStyle(id: string | null | undefined): AppIconStyle {
  return APP_ICONS.find((i) => i.id === id) ?? APP_ICONS[0];
}
