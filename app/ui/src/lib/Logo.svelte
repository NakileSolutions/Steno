<script lang="ts">
  import { NIB_HOLE, NIB_PATHS, TILE_STROKE, appIconStyle } from './appIcons';
  // Logo Sténo : bec de plume au trait, onde sonore au centre (d'après assets/logo.jpg).
  // `tile` adds the app icon's gradient background: the `icon` chosen (`profile.app_icon`), the
  // default navy one otherwise. Same drawing as the Dock icons (`appIcons.ts`).
  // Decorative unless given a `title`: every place that shows it today writes "Sténo" or a heading
  // right next to it, so assistive technology skips it (WCAG 1.1.1, issue #302). Give a translated
  // `title` only where the logo stands alone.
  let { size = 24, tile = false, title, icon }: { size?: number; tile?: boolean; title?: string; icon?: string | null } = $props();
  const uid = Math.random().toString(36).slice(2, 8);
  const style = $derived(appIconStyle(icon));
</script>

<svg
  width={size}
  height={size}
  viewBox={tile ? '0 0 100 100' : '24 16 52 68'}
  role={title ? 'img' : undefined}
  aria-label={title || undefined}
  aria-hidden={title ? undefined : 'true'}
  class="logo"
  style={tile ? '' : 'color: currentColor'}
>
  {#if tile}
    <defs>
      <linearGradient id="lg-{uid}" x1="0" y1="0" x2="0" y2="1">
        <stop offset="0" stop-color={style.top} />
        <stop offset="1" stop-color={style.bottom} />
      </linearGradient>
    </defs>
    <rect x="0" y="0" width="100" height="100" rx="22" fill="url(#lg-{uid})" />
    {#if style.edge}<rect x="0.3" y="0.3" width="99.4" height="99.4" rx="21.7" fill="none" stroke={style.edge} stroke-width="0.6" />{/if}
  {/if}
  <g
    fill="none"
    stroke={tile ? style.stroke : 'currentColor'}
    stroke-width={tile ? TILE_STROKE : 2.4}
    stroke-linecap="round"
    stroke-linejoin="round"
  >
    {#each NIB_PATHS as d (d)}<path {d} />{/each}
    <circle cx={NIB_HOLE.cx} cy={NIB_HOLE.cy} r={NIB_HOLE.r} />
  </g>
</svg>

<style>
  .logo {
    display: block;
    flex: none;
  }
</style>
