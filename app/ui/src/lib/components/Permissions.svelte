<script lang="ts">
  // Droits macOS : état de chaque droit, bouton pour le demander (invite système) ou pour
  // ouvrir directement la bonne page des Réglages Système. Utilisé par l'assistant de premier
  // lancement et par Réglages → Permissions. L'état est relu régulièrement, pour refléter un
  // changement fait dans les Réglages Système.
  //
  // Linux : rien à autoriser. On montre le serveur son (PulseAudio, ou PipeWire avec
  // pipewire-pulse) et l'état de la capture remonté par le sidecar (micro, audio des apps),
  // avec un bouton vers les réglages du son.
  //
  // Windows: only the microphone needs a permission (Settings › Privacy & security › Microphone,
  // "Let desktop apps access your microphone"); an app's sound is captured without one.
  import { onMount } from 'svelte';
  import { api } from '../api';
  import type { PermissionKind, Permissions } from '../types';
  import { toastError } from '../ui.svelte';
  import Icon from './Icon.svelte';
  import { t, tk } from '../i18n.svelte';
  import { isLinux, isWindows } from '../platform';

  const LINUX_ROWS: { kind: PermissionKind; label: string; why: string }[] = [
    { kind: 'microphone', label: tk('Micro'), why: tk('Transcrire votre voix et détecter le mot d’appel.') },
    { kind: 'system_audio', label: tk('Audio des apps'), why: tk('Entendre les autres participants dans l’app de l’appel (Teams, Slack, Zoom…).') },
  ];
  const LINUX_LABEL = { granted: tk('Disponible'), denied: tk('Inaccessible'), unknown: tk('Vérifié au démarrage de l’écoute') };

  const WINDOWS_ROWS: { kind: PermissionKind; label: string; why: string; button: string; status: Record<'granted' | 'denied' | 'unknown', string> }[] = [
    {
      kind: 'microphone',
      label: tk('Micro'),
      why: tk('Transcrire votre voix et détecter le mot d’appel.'),
      button: tk('Paramètres de confidentialité'),
      status: { granted: tk('Autorisé'), denied: tk('Refusé'), unknown: tk('Vérifié au démarrage de l’écoute') },
    },
    {
      kind: 'system_audio',
      label: tk('Audio des apps'),
      why: tk('Entendre les autres participants dans l’app de l’appel (Teams, Slack, Zoom…).'),
      button: tk('Paramètres du son'),
      status: LINUX_LABEL,
    },
  ];

  const ROWS: { kind: PermissionKind; label: string; why: string; pane: string; optional?: boolean }[] = [
    { kind: 'microphone', label: tk('Micro'), why: tk('Transcrire votre voix et détecter le mot d’appel.'), pane: tk('Micro') },
    {
      kind: 'system_audio',
      label: tk('Audio du système'),
      why: tk('Entendre les autres participants dans l’app de l’appel (Teams, Slack, Zoom…).'),
      pane: tk('Enregistrement de l’écran et de l’audio système'),
    },
    { kind: 'accessibility', label: tk('Accessibilité'), why: tk('Lire le titre de l’appel en cours.'), pane: tk('Accessibilité'), optional: true },
    { kind: 'calendar', label: tk('Calendriers'), why: tk('Proposer vos réunions à venir et nommer les participants invités.'), pane: tk('Calendriers'), optional: true },
  ];

  let perms = $state<Permissions | null>(null);
  let asked = $state<Partial<Record<PermissionKind, boolean>>>({});

  /** Linux (d'après l'agent utilisateur, comme le reste de l'interface). */
  const linux = isLinux;
  const windows = isWindows;

  async function refresh() {
    try {
      perms = await api.getPermissions();
    } catch {
      // Le prochain passage réessaiera.
    }
  }

  // Polling: every POLL_MS while the window is visible and something can still change on its
  // own (a shown permission not granted, capture not started, no answer yet), and for BURST_MS
  // after a request or "open settings" click. Otherwise the `focus` and `visibilitychange`
  // refreshes are enough: each call can spawn `pactl info` on Linux.
  const POLL_MS = 1500;
  const BURST_MS = 30_000;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let burstUntil = 0;
  let mounted = false;

  function needsPoll(): boolean {
    if (document.hidden) return false;
    if (Date.now() < burstUntil) return true;
    if (!perms || !perms.available) return true;
    if (linux && !perms.sound_server) return true;
    return (linux ? LINUX_ROWS : windows ? WINDOWS_ROWS : ROWS).some((r) => perms?.[r.kind] !== 'granted');
  }

  /** Refreshes now, then schedules the next refresh if polling is still needed. */
  async function poll() {
    clearTimeout(timer);
    timer = undefined;
    await refresh();
    if (!mounted) return;
    clearTimeout(timer);
    timer = needsPoll() ? setTimeout(poll, POLL_MS) : undefined;
  }

  function startBurst() {
    burstUntil = Date.now() + BURST_MS;
    if (timer === undefined && !document.hidden) timer = setTimeout(poll, POLL_MS);
  }

  onMount(() => {
    mounted = true;
    poll();
    const onFocus = () => poll();
    const onVisibility = () => {
      if (document.hidden) {
        clearTimeout(timer);
        timer = undefined;
      } else {
        poll();
      }
    };
    window.addEventListener('focus', onFocus);
    document.addEventListener('visibilitychange', onVisibility);
    return () => {
      mounted = false;
      clearTimeout(timer);
      window.removeEventListener('focus', onFocus);
      document.removeEventListener('visibilitychange', onVisibility);
    };
  });

  async function request(kind: PermissionKind) {
    try {
      await api.requestPermission(kind);
      asked[kind] = true;
      startBurst();
      setTimeout(refresh, 800);
    } catch (e) {
      toastError(e);
    }
  }
  async function openSettings(kind: PermissionKind) {
    try {
      await api.openPermissionSettings(kind);
      startBurst();
    } catch (e) {
      toastError(e);
    }
  }

  const LABEL = { granted: tk('Autorisé'), denied: tk('Refusé'), unknown: tk('Pas encore demandé') };
  const BADGE = { granted: 'ok', denied: 'err', unknown: 'warn' } as const;
  const ICON = { granted: 'check', denied: 'x', unknown: 'warn' } as const;
</script>

{#if linux}
<ul class="perms">
  <li class={perms?.sound_server ? 'granted' : perms ? 'denied' : 'unknown'}>
    <span class="st"><Icon name={perms?.sound_server ? 'check' : perms ? 'x' : 'warn'} size={14} stroke={2} /></span>
    <div class="grow">
      <p>
        <strong>{t('Serveur son')}</strong>
        <span class="badge {perms?.sound_server ? 'ok' : perms ? 'err' : 'warn'}">{perms ? (perms.sound_server ? t('Joignable') : t('Introuvable')) : '…'}</span>
      </p>
      {#if perms?.sound_server}
        <p class="small muted mono">{perms.sound_server}</p>
      {:else if perms}
        <p class="small hint">{t('Aucun serveur PulseAudio ou PipeWire joignable : installez pipewire-pulse (sudo apt install pipewire-pulse), puis reconnectez-vous.')}</p>
      {/if}
    </div>
  </li>
  {#each LINUX_ROWS as r (r.kind)}
    {@const v = perms?.[r.kind] ?? 'unknown'}
    <li class={v}>
      <span class="st"><Icon name={ICON[v]} size={14} stroke={2} /></span>
      <div class="grow">
        <p>
          <strong>{t(r.label)}</strong>
          <span class="badge {BADGE[v]}">{perms ? t(LINUX_LABEL[v]) : '…'}</span>
        </p>
        <p class="small muted">{t(r.why)}</p>
        {#if v === 'denied'}
          <p class="small hint">{t('Vérifiez le serveur son et le périphérique choisi dans les réglages du son. Une app confinée (Flatpak, Snap) peut aussi en être empêchée.')}</p>
        {/if}
      </div>
      <div class="acts">
        <button class="btn ghost sm" onclick={() => openSettings(r.kind)}>{t('Réglages du son')}</button>
      </div>
    </li>
  {/each}
</ul>
<p class="small faint">{t('Sous Linux, aucune autorisation n’est à accorder : Sténo capte le micro et le son des apps par le serveur son.')}</p>
{:else if windows}
<ul class="perms">
  {#each WINDOWS_ROWS as r (r.kind)}
    {@const v = perms?.[r.kind] ?? 'unknown'}
    <li class={v}>
      <span class="st"><Icon name={ICON[v]} size={14} stroke={2} /></span>
      <div class="grow">
        <p>
          <strong>{t(r.label)}</strong>
          <span class="badge {BADGE[v]}">{perms ? t(r.status[v]) : '…'}</span>
        </p>
        <p class="small muted">{t(r.why)}</p>
        {#if v === 'denied' && r.kind === 'microphone'}
          <p class="small hint">{t('Dans Paramètres Windows → Confidentialité et sécurité → Microphone, activez l’accès au microphone et « Autoriser les applications de bureau à accéder à votre microphone ».')}</p>
        {:else if v === 'denied'}
          <p class="small hint">{t('Vérifiez la sortie audio choisie dans Paramètres Windows → Système → Son.')}</p>
        {/if}
      </div>
      <div class="acts">
        <button class="btn sm" class:ghost={v !== 'denied'} class:primary={v === 'denied'} onclick={() => openSettings(r.kind)}>{t(r.button)}</button>
      </div>
    </li>
  {/each}
</ul>
<p class="small faint">{t('Sous Windows, seul le micro demande une autorisation : Sténo capte le son des apps de l’appel sans autorisation.')}</p>
{:else}
<ul class="perms">
  {#each ROWS as r (r.kind)}
    {@const v = perms?.[r.kind] ?? 'unknown'}
    <li class={v}>
      <span class="st"><Icon name={ICON[v]} size={14} stroke={2} /></span>
      <div class="grow">
        <p>
          <strong>{t(r.label)}</strong>
          {#if r.optional}<span class="faint small">{t('facultatif')}</span>{/if}
          <span class="badge {BADGE[v]}">{perms ? t(LABEL[v]) : '…'}</span>
        </p>
        <p class="small muted">{t(r.why)}</p>
        {#if v === 'denied'}
          <p class="small hint">{t('macOS ne redemandera pas : cochez Sténo dans Réglages Système → Confidentialité et sécurité → {pane}.', { pane: t(r.pane) })}</p>
        {:else if v === 'unknown' && asked[r.kind]}
          <p class="small hint">{t('Aucune fenêtre ? Ouvrez les Réglages Système et cochez Sténo dans « {pane} ».', { pane: t(r.pane) })}</p>
        {/if}
      </div>
      <div class="acts">
        {#if v === 'unknown' && perms?.available}
          <button class="btn primary sm" onclick={() => request(r.kind)}>{t('Autoriser')}</button>
          <button class="btn ghost sm" onclick={() => openSettings(r.kind)}>{t('Réglages Système')}</button>
        {:else if v === 'granted'}
          <button class="btn ghost sm" onclick={() => openSettings(r.kind)} title={t('Ouvrir la page {pane} des Réglages Système', { pane: t(r.pane) })}>{t('Réglages Système')}</button>
        {:else}
          <button class="btn sm" class:primary={v === 'denied'} onclick={() => openSettings(r.kind)}>{t('Ouvrir les Réglages Système')}</button>
        {/if}
      </div>
    </li>
  {/each}
</ul>
{/if}
{#if perms && !perms.available}
  <p class="small warnc"><Icon name="warn" size={13} /> {t('Capture audio non démarrée : l’état affiché peut être ancien et les demandes directes sont indisponibles.')}</p>
{/if}

<style>
  .perms { list-style: none; margin: 0; padding: 4px 0; border: 1px solid var(--line); border-radius: var(--radius-lg); background: var(--surface); box-shadow: var(--shadow-sm); }
  .perms li { display: flex; align-items: flex-start; gap: 12px; padding: 12px 14px; border-top: 1px solid var(--line); }
  .perms li:first-child { border-top: 0; }
  .perms p { line-height: 1.45; display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .perms p + p { margin-top: 2px; }
  .st { width: 22px; height: 22px; border-radius: 50%; display: grid; place-items: center; flex: none; margin-top: 1px; }
  .granted .st { background: var(--ok-soft); color: var(--ok); }
  .unknown .st { background: var(--warn-soft); color: var(--warn); }
  .denied .st { background: var(--err-soft); color: var(--err); }
  .hint { color: var(--text-2); }
  .acts { display: flex; gap: 6px; flex: none; align-items: center; }
  .warnc { color: var(--warn); display: flex; align-items: center; gap: 6px; margin-top: 8px; }
</style>
