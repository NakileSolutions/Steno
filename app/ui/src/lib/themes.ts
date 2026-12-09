// Colour themes of the interface (`profile.color_theme`). The ids and the icon of each theme match
// `COLOR_THEMES` in `crates/steno-core/src/settings/mod.rs`; the colours are in `app.css`
// (`:root[data-theme='…']`, light at the top level and dark inside the dark media query). Each theme
// has a light and a dark version: the Appearance setting (`profile.theme`) chooses which.

import { THEME_ICON, type AppIcon } from './appIcons';

export type ColorTheme =
  | 'steno' | 'ocean' | 'lagoon' | 'forest' | 'olive' | 'sand' | 'terracotta' | 'peony' | 'dusk' | 'amethyst'
  | 'graphite' | 'contrast' | 'midnight';

/** The colours a theme card shows in Settings, copied from its tokens (checked by
 *  `theme-contrast.test.ts`): sidebar (`--side-1`), window (`--bg`), card (`--surface`), line
 *  (`--line-strong` composited), and accent (`--accent`). */
export type ThemePreview = { side: string; bg: string; surface: string; line: string; accent: string };

/** Each theme, the default first. `label` is the French name (`t(label)` translates it); `icon` is
 *  the app icon shown when the icon setting is "Matching the theme". */
export const COLOR_THEMES: readonly { id: ColorTheme; label: string; icon: AppIcon; preview: Record<'light' | 'dark', ThemePreview> }[] = [
  {
    id: 'steno',
    label: 'Sténo',
    icon: 'classic',
    preview: {
      light: { side: '#1f2433', bg: '#f7f6f3', surface: '#ffffff', line: '#dfe0e1', accent: '#4f5ee8' },
      dark: { side: '#1b1f2b', bg: '#17191f', surface: '#1e2129', line: '#3b3e45', accent: '#5562ea' },
    },
  },
  {
    id: 'ocean',
    label: 'Océan',
    icon: 'ocean',
    preview: {
      light: { side: '#0a2435', bg: '#fcfdfe', surface: '#ffffff', line: '#e0e1e1', accent: '#0173aa' },
      dark: { side: '#041e2e', bg: '#0f171d', surface: '#141c22', line: '#32393e', accent: '#0378b1' },
    },
  },
  {
    id: 'lagoon',
    label: 'Lagon',
    icon: 'lagoon',
    preview: {
      light: { side: '#042827', bg: '#ffffff', surface: '#ffffff', line: '#e0e1e0', accent: '#047a77' },
      dark: { side: '#002120', bg: '#101a19', surface: '#182221', line: '#363e3d', accent: '#04807d' },
    },
  },
  {
    id: 'forest',
    label: 'Forêt',
    icon: 'forest',
    preview: {
      light: { side: '#122617', bg: '#f7fef8', surface: '#ffffff', line: '#dfe0e0', accent: '#057e39' },
      dark: { side: '#0f2314', bg: '#111712', surface: '#1b221c', line: '#393f3a', accent: '#05843c' },
    },
  },
  {
    id: 'olive',
    label: 'Olive',
    icon: 'olive',
    preview: {
      light: { side: '#23240f', bg: '#f8f9ee', surface: '#ffffff', line: '#dfe0df', accent: '#6e7204' },
      dark: { side: '#1e1f0b', bg: '#181812', surface: '#20211a', line: '#3d3e38', accent: '#727605' },
    },
  },
  {
    id: 'sand',
    label: 'Sable',
    icon: 'sand',
    preview: {
      light: { side: '#291f18', bg: '#ffffff', surface: '#ffffff', line: '#e1e0de', accent: '#856645' },
      dark: { side: '#231a13', bg: '#1c1712', surface: '#221e19', line: '#3e3b36', accent: '#896d4a' },
    },
  },
  {
    id: 'terracotta',
    label: 'Terre cuite',
    icon: 'terracotta',
    preview: {
      light: { side: '#321e15', bg: '#fffdfc', surface: '#ffffff', line: '#e0dfdf', accent: '#af5223' },
      dark: { side: '#2a170e', bg: '#1d1613', surface: '#201a17', line: '#3c3734', accent: '#b2572a' },
    },
  },
  {
    id: 'peony',
    label: 'Pivoine',
    icon: 'peony',
    preview: {
      light: { side: '#331924', bg: '#fefefe', surface: '#ffffff', line: '#e1e0e0', accent: '#bc3978' },
      dark: { side: '#2e141e', bg: '#1f1619', surface: '#241b1e', line: '#40383b', accent: '#c74682' },
    },
  },
  {
    id: 'dusk',
    label: 'Crépuscule',
    icon: 'dusk',
    preview: {
      light: { side: '#132038', bg: '#ffffff', surface: '#ffffff', line: '#e0e1e1', accent: '#b437ad' },
      dark: { side: '#0f1c34', bg: '#12171f', surface: '#141921', line: '#31353c', accent: '#bc43b6' },
    },
  },
  {
    id: 'amethyst',
    label: 'Améthyste',
    icon: 'amethyst',
    preview: {
      light: { side: '#291d37', bg: '#faf7fd', surface: '#ffffff', line: '#dfdfe0', accent: '#904bce' },
      dark: { side: '#251932', bg: '#1b1720', surface: '#1f1b24', line: '#3c3940', accent: '#9451d2' },
    },
  },
  {
    id: 'graphite',
    label: 'Graphite',
    icon: 'graphite',
    preview: {
      light: { side: '#202225', bg: '#ffffff', surface: '#ffffff', line: '#e0e0e0', accent: '#636e7b' },
      dark: { side: '#1c1e21', bg: '#18191a', surface: '#202123', line: '#3d3e3f', accent: '#687380' },
    },
  },
  {
    id: 'contrast',
    label: 'Contraste élevé',
    icon: 'midnight',
    preview: {
      light: { side: '#000000', bg: '#ffffff', surface: '#ffffff', line: '#666666', accent: '#0033cc' },
      dark: { side: '#000000', bg: '#000000', surface: '#0a0a0a', line: '#9d9d9d', accent: '#ffe14d' },
    },
  },
  {
    id: 'midnight',
    label: 'Minuit',
    icon: 'midnight',
    preview: {
      light: { side: '#0a0a0a', bg: '#fafafa', surface: '#ffffff', line: '#e0e0e0', accent: '#4660e8' },
      dark: { side: '#000000', bg: '#000000', surface: '#0c0c0d', line: '#2c2c2c', accent: '#4a64ea' },
    },
  },
];

export const DEFAULT_THEME: ColorTheme = 'steno';

/** Remembered by every window of this computer, so a window paints in its theme before the
 *  settings arrive. Not personal: a theme name. */
const KEY = 'steno.theme';

function known(id: unknown): id is ColorTheme {
  return COLOR_THEMES.some((th) => th.id === id);
}

/** The app icon shown for the icon setting `icon` (`theme`: the colour theme's own). */
export function shownAppIcon(icon: string | null | undefined, theme: string | null | undefined): AppIcon {
  if (icon && icon !== THEME_ICON) return icon as AppIcon;
  return (COLOR_THEMES.find((th) => th.id === theme) ?? COLOR_THEMES[0]).icon;
}

/** Paints the interface in the theme `id` (an unknown one: the default). */
export function applyTheme(id: string | null | undefined): void {
  const theme = known(id) ? id : DEFAULT_THEME;
  if (typeof document !== 'undefined') {
    if (theme === DEFAULT_THEME) delete document.documentElement.dataset.theme;
    else document.documentElement.dataset.theme = theme;
  }
  try {
    if (theme === DEFAULT_THEME) localStorage.removeItem(KEY);
    else localStorage.setItem(KEY, theme);
  } catch {
    // Storage unavailable (private browsing in HTTP mode): the settings still apply it.
  }
}

/** The theme remembered by `applyTheme`, applied at start before the first paint. */
export function applyRememberedTheme(): void {
  let saved: string | null = null;
  try {
    saved = localStorage.getItem(KEY);
  } catch {
    saved = null;
  }
  applyTheme(saved);
}
