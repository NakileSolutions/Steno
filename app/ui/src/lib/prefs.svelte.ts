// Réglages utiles à l'affichage hors de l'écran Réglages (mot d'appel, raccourci, verbe d'arrêt,
// noms des apps de visio).

import { api, onEvent } from './api';
import { DEFAULT_CALL_APPS, consentMessage, formatShortcut, globalShortcutsUsable, normalizeSettings, notePhrase, searchPhrase, stopPhrase } from './listening';
import type { CallApp, Permissions, Settings } from './types';
import type { AppIcon } from './appIcons';
import { setLang, t } from './i18n.svelte';
import { applyTheme, shownAppIcon } from './themes';

export const prefs = $state({
  wake: 'Sténo',
  /** Configured stop verbs (empty: the interface language's default, see `stopPhrase`). */
  stopVerbs: [] as string[],
  /** Configured search and note verbs, for the voice hints (`searchVoice`, `noteVoice`). */
  searchVerbs: [] as string[],
  noteVerbs: [] as string[],
  toggle: 'Ctrl+Alt+S',
  callApps: DEFAULT_CALL_APPS.map((a) => ({ ...a })) as CallApp[],
  /** Micro choisi (`null` = micro par défaut du système) et son nom au moment du choix. */
  inputDevice: null as string | null,
  inputDeviceName: null as string | null,
  /** Rappel d'information des participants au début de l'écoute, et le message à copier. */
  consentReminder: true,
  /** Saved message; read it through `consentMessage()` so a never-edited default follows the language. */
  consentMessage: '',
  /** End-of-meeting retranscription language (`auto`, `off` or an ISO code), for the transcript's `lang`. */
  finalTranscription: 'auto',
  /** The global toggle shortcut works (false under Wayland or when registration failed). */
  globalShortcuts: true,
  /** The `/` key alone jumps to the search field (can be turned off, WCAG 2.1.4). */
  slashSearch: true,
  /** App icon shown (`profile.app_icon`, or the colour theme's): the logo tiles in the interface follow it. */
  appIcon: 'classic' as AppIcon,
});

export function setPrefs(s: Settings): void {
  setLang(s.profile?.language ?? 'auto');
  applyTheme(s.profile?.color_theme);
  prefs.wake = s.voice.wake_word || 'Sténo';
  prefs.stopVerbs = [...(s.voice.verbs.stop ?? [])];
  prefs.searchVerbs = [...(s.voice.verbs.search ?? [])];
  prefs.noteVerbs = [...(s.voice.verbs.note ?? [])];
  prefs.toggle = s.audio.shortcuts.toggle || 'Ctrl+Alt+S';
  prefs.inputDevice = s.audio.input_device ?? null;
  prefs.inputDeviceName = s.audio.input_device_name ?? null;
  prefs.consentReminder = s.privacy?.consent_reminder ?? true;
  prefs.consentMessage = s.privacy?.consent_message ?? '';
  prefs.finalTranscription = s.audio.final_transcription ?? 'auto';
  prefs.slashSearch = s.profile?.slash_search ?? true;
  prefs.appIcon = shownAppIcon(s.profile?.app_icon, s.profile?.color_theme);
  if (Array.isArray(s.audio.call_apps)) prefs.callApps = s.audio.call_apps.map((a) => ({ ...a }));
}

/** Records whether the app's global shortcuts work (`get_permissions`); `null`: unknown. */
export function setShortcutPermissions(p: Pick<Permissions, 'session' | 'global_shortcuts'> | null): void {
  prefs.globalShortcuts = globalShortcutsUsable(p);
}

function loadShortcutPermissions(): void {
  api.getPermissions().then(setShortcutPermissions).catch(() => {});
}

let started = false;
export function loadPrefs(): void {
  if (started) return;
  started = true;
  api.getSettings().then(setPrefs).catch(() => {});
  loadShortcutPermissions();
  // Settings saved in another window (main window ↔ menu bar panel, which stays loaded in
  // the background): language, wake word and shortcuts follow. Saved shortcuts are registered
  // again, so whether they work is asked again too.
  onEvent('steno://settings', (s) => {
    setPrefs(normalizeSettings(s));
    loadShortcutPermissions();
  });
}

/** Consent message to copy into the call's chat, in the interface language unless edited. */
/** `lang`: language of the meeting's project, for a never-edited message. */
export function consentToCopy(lang?: string | null): string {
  return consentMessage(prefs.consentMessage, lang);
}

/** The toggle shortcut to show (« ⌃⌥S »), or `''` when none is set or global shortcuts do not work. */
export function toggleShortcut(): string {
  return prefs.globalShortcuts ? formatShortcut(prefs.toggle) : '';
}

/** « Pour arrêter : bouton, ⌃⌥S, ou dites « Sténo, arrête l’écoute » ». */
export function stopHint(): string {
  const sc = toggleShortcut();
  const phrase = stopPhrase(prefs.wake, { stop: prefs.stopVerbs });
  return sc
    ? t('Pour arrêter : bouton, {shortcut}, ou dites « {phrase} »', { shortcut: sc, phrase })
    : t('Pour arrêter : bouton, ou dites « {phrase} »', { phrase });
}

/** « Sténo, cherche » with the configured wake word and search verb, for the voice hints. */
export function searchVoice(): string {
  return searchPhrase(prefs.wake, { search: prefs.searchVerbs });
}

/** « Sténo, note » with the configured wake word and note verb, for the voice hints. */
export function noteVoice(): string {
  return notePhrase(prefs.wake, { note: prefs.noteVerbs });
}
