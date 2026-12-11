// Logique pure autour de l'écoute : jamais de démarrage ni d'arrêt automatique,
// seulement des propositions (appel détecté dans une app de visio) et des rappels (comment arrêter).

import type { CallApp, LiveCall, LiveState, Permissions, Settings, VoiceVerbs } from './types';
import { normalizeAgentSettings } from './agents';
import { i18n, t, tk, type Lang } from './i18n.svelte';
import { platform as currentPlatform, type Platform } from './platform';

/** Built-in stop verbs of each interface language (the core recognises both by default). */
const STOP_VERBS: Record<Lang, string[]> = {
  fr: ['arrête l’écoute', 'arrête d’écouter', 'arrête la transcription', 'termine la réunion', 'fin de la réunion'],
  en: ['stop listening', 'end the meeting'],
};

/** Built-in search and note verbs of each interface language, as in the core's defaults. */
const SEARCH_VERBS: Record<Lang, string[]> = { fr: ['cherche', 'recherche', 'regarde', 'trouve'], en: ['search', 'find', 'look up', 'look for'] };
const NOTE_VERBS: Record<Lang, string[]> = { fr: ['note', 'ajoute une action', 'retiens'], en: ['take a note', 'add an action', 'remember'] };

/** Stop verb shown when none is set, in the interface language. */
export function defaultStopVerb(): string {
  return STOP_VERBS[i18n.lang][0];
}

/** L'écoute est en cours (ou en pause) : il y a quelque chose à arrêter. */
export function isListening(s: Pick<LiveState, 'state'>): boolean {
  return s.state === 'listening' || s.state === 'paused';
}

/** What a screen reader announces about the listening (`LiveAnnouncer`). */
export type LiveSnapshot = Pick<LiveState, 'state' | 'sidecar'> & { micGone: boolean };

/** The audio is down during a meeting (starting up with it is not a failure). */
const audioDown = (s: LiveSnapshot) => isListening(s) && s.sidecar !== 'running' && s.sidecar !== 'starting';

/**
 * Sentence to announce when the listening changed between two live states, or `null`.
 * The state can change without the user touching the window (voice command, shortcut,
 * menu bar, audio failure): a screen reader user must be told (WCAG 4.1.3).
 */
export function liveAnnouncement(prev: LiveSnapshot, next: LiveSnapshot): string | null {
  const said: string[] = [];
  if (prev.state !== next.state) {
    if (next.state === 'listening') said.push(prev.state === 'paused' ? t('Écoute reprise.') : t('Écoute démarrée.'));
    else if (next.state === 'paused') said.push(t('Écoute mise en pause : rien n’est transcrit jusqu’à la reprise.'));
    else if (isListening(prev)) said.push(t('Écoute arrêtée.'));
  }
  if (!audioDown(prev) && audioDown(next)) said.push(t('Audio indisponible : rien n’est transcrit.'));
  else if (audioDown(prev) && isListening(next) && next.sidecar === 'running') said.push(t('Audio rétabli.'));
  if (isListening(next) && next.micGone && !(prev.micGone && isListening(prev))) said.push(t('Micro choisi débranché : micro par défaut utilisé.'));
  return said.length ? said.join(' ') : null;
}

// ---------- Apps de visio (contracts.md §4 `audio.call_apps`) ----------

/** Apps de visio par défaut sur macOS : préfixes de bundle (copie de contracts.md §4). */
export const MACOS_CALL_APPS: readonly CallApp[] = [
  { id: 'teams', name: 'Microsoft Teams', bundles: ['com.microsoft.teams2', 'com.microsoft.teams'], enabled: true, browser: false },
  { id: 'slack', name: 'Slack', bundles: ['com.tinyspeck.slackmacgap'], enabled: true, browser: false },
  { id: 'zoom', name: 'Zoom', bundles: ['us.zoom.xos', 'us.zoom.CptHost'], enabled: true, browser: false },
  { id: 'webex', name: 'Webex', bundles: ['Cisco-Systems.Spark', 'com.cisco.webexmeetingsapp', 'com.webex.meetingmanager'], enabled: true, browser: false },
  { id: 'discord', name: 'Discord', bundles: ['com.hnc.Discord'], enabled: true, browser: false },
  { id: 'facetime', name: 'FaceTime', bundles: ['com.apple.FaceTime'], enabled: true, browser: false },
  {
    id: 'browser', name: tk('Navigateur (Google Meet…)'),
    bundles: ['com.google.Chrome', 'com.apple.Safari', 'company.thebrowser.Browser', 'com.microsoft.edgemac', 'org.mozilla.firefox', 'com.brave.Browser'],
    enabled: false, browser: true,
  },
];

/**
 * Apps de visio par défaut sous Linux (copie de `linux_call_apps` dans le cœur) : nom de
 * l'exécutable du processus audio, identifiant Flatpak ou Snap (préfixe, sans casse).
 */
export const LINUX_CALL_APPS: readonly CallApp[] = [
  { id: 'teams', name: 'Microsoft Teams', bundles: ['teams-for-linux', 'com.github.IsmaelMartinez.teams_for_linux', 'teams'], enabled: true, browser: false },
  { id: 'slack', name: 'Slack', bundles: ['slack', 'com.slack.Slack'], enabled: true, browser: false },
  { id: 'zoom', name: 'Zoom', bundles: ['zoom', 'us.zoom.Zoom'], enabled: true, browser: false },
  { id: 'webex', name: 'Webex', bundles: ['webex', 'CiscoCollabHost', 'com.cisco.webex'], enabled: true, browser: false },
  { id: 'discord', name: 'Discord', bundles: ['discord', 'Discord', 'com.discordapp.Discord', 'vesktop', 'dev.vencord.Vesktop'], enabled: true, browser: false },
  {
    id: 'browser', name: tk('Navigateur (Google Meet…)'),
    bundles: [
      'chrome', 'google-chrome', 'chromium', 'com.google.Chrome', 'org.chromium.Chromium', 'firefox', 'org.mozilla.firefox',
      'msedge', 'microsoft-edge', 'com.microsoft.Edge', 'brave', 'com.brave.Browser', 'vivaldi', 'opera',
    ],
    enabled: false, browser: true,
  },
];

/**
 * Default call apps on Windows (copy of `windows_call_apps` in the core): start of the
 * executable's file name, case-insensitive.
 */
export const WINDOWS_CALL_APPS: readonly CallApp[] = [
  { id: 'teams', name: 'Microsoft Teams', bundles: ['ms-teams', 'teams.exe'], enabled: true, browser: false },
  { id: 'slack', name: 'Slack', bundles: ['slack.exe'], enabled: true, browser: false },
  { id: 'zoom', name: 'Zoom', bundles: ['zoom.exe'], enabled: true, browser: false },
  { id: 'webex', name: 'Webex', bundles: ['webex', 'CiscoCollabHost.exe'], enabled: true, browser: false },
  { id: 'discord', name: 'Discord', bundles: ['discord.exe', 'vesktop.exe'], enabled: true, browser: false },
  {
    id: 'browser', name: tk('Navigateur (Google Meet…)'),
    bundles: ['chrome.exe', 'msedge.exe', 'firefox.exe', 'brave.exe', 'vivaldi.exe', 'opera.exe'],
    enabled: false, browser: true,
  },
];

/** Apps de visio par défaut du système. */
export function callAppsFor(p: Platform): readonly CallApp[] {
  return p === 'linux' ? LINUX_CALL_APPS : p === 'windows' ? WINDOWS_CALL_APPS : MACOS_CALL_APPS;
}

/** Liste par défaut des apps de visio surveillées, pour le système courant. */
export const DEFAULT_CALL_APPS: readonly CallApp[] = callAppsFor(currentPlatform);

export const defaultCallApps = (): CallApp[] => DEFAULT_CALL_APPS.map((a) => ({ ...a, bundles: [...a.bundles] }));

/** App de la liste par défaut (non supprimable, seulement désactivable). */
export const isBuiltinCallApp = (id: string): boolean => DEFAULT_CALL_APPS.some((a) => a.id === id);

/**
 * Name of a call app to display. The core saves the built-in apps with their French names, so a
 * built-in app whose name was never edited is shown in the interface language; a renamed one, or
 * an added one, is shown as typed.
 */
export function callAppName(app: Pick<CallApp, 'id' | 'name'>): string {
  const builtin = DEFAULT_CALL_APPS.find((a) => a.id === app.id);
  return builtin && app.name === builtin.name ? t(builtin.name) : app.name;
}

type Apps = readonly CallApp[] | null | undefined;
const findApp = (id: string | null | undefined, apps: Apps) => (id ? (apps ?? DEFAULT_CALL_APPS).find((a) => a.id === id) : undefined);

/** L'app capte tout le son d'un navigateur (Google Meet…). */
export function isBrowserApp(id: string | null | undefined, apps?: Apps): boolean {
  const a = findApp(id, apps) ?? findApp(id, DEFAULT_CALL_APPS);
  return a ? a.browser : id === 'browser';
}

/**
 * Nom court d'une app pour les libellés : « Teams » pour Microsoft Teams, sinon le nom
 * de l'app (réglages, puis nom transmis par le cœur, puis identifiant).
 */
export function callAppShortName(id: string | null | undefined, appName?: string | null, apps?: Apps): string {
  const shown = (n: string | null | undefined) => (n?.trim() ? callAppName({ id: id ?? '', name: n.trim() }) : '');
  const name = shown(findApp(id, apps)?.name) || shown(appName) || shown(findApp(id, DEFAULT_CALL_APPS)?.name) || id?.trim() || '';
  if (id === 'teams' || /^microsoft teams$/i.test(name)) return 'Teams';
  return name || t('visio');
}

export type CallOffer = {
  app: string | null;
  /** Titre de l'appel (ou titre générique s'il est illisible). */
  title: string;
  /** « Appel Slack détecté », « Appel détecté dans le navigateur ». */
  heading: string;
  /** Libellé complet : « Appel Slack détecté : Huddle… ». */
  label: string;
  browser: boolean;
};

/** Libellé d'un appel détecté, sans le titre : « Appel Teams détecté ». */
export function callHeading(call: Pick<LiveCall, 'app' | 'app_name'>, apps?: Apps): string {
  if (isBrowserApp(call.app, apps)) return t('Appel détecté dans le navigateur');
  return t('Appel {app} détecté', { app: callAppShortName(call.app, call.app_name, apps) });
}

/** Libellé complet : « Appel Teams détecté : Daily ORION ». */
export function callLabel(call: Pick<LiveCall, 'app' | 'app_name' | 'title'>, apps?: Apps): string {
  return t('{heading} : {title}', { heading: callHeading(call, apps), title: callTitle(call, apps) });
}

function callTitle(call: Pick<LiveCall, 'app' | 'app_name' | 'title'>, apps?: Apps): string {
  const title = call.title?.trim();
  if (title) return title;
  return isBrowserApp(call.app, apps) ? t('Appel sans titre') : t('Appel {app}', { app: callAppShortName(call.app, call.app_name, apps) });
}

/**
 * Proposition à afficher quand un appel est détecté et que rien n'écoute ;
 * `null` s'il n'y a rien à proposer. Un appel sans titre lisible reçoit un titre générique
 * (« Appel Teams »).
 */
export function callOffer(s: Pick<LiveState, 'state' | 'call'>, apps?: Apps): CallOffer | null {
  if (s.state !== 'idle' || !s.call?.active) return null;
  const heading = callHeading(s.call, apps);
  const title = callTitle(s.call, apps);
  return { app: s.call.app, title, heading, label: t('{heading} : {title}', { heading, title }), browser: isBrowserApp(s.call.app, apps) };
}

/** Puce d'une réunion : nom court de l'app de l'appel, `null` sans appel. */
/** `call_app` d'une réunion en présentiel (micro de l'ordinateur seul). */
export const ROOM = 'room';

export function meetingCallChip(callApp: string | null | undefined, apps?: Apps): string | null {
  if (!callApp) return null;
  if (callApp === ROOM) return t('En présentiel');
  if (isBrowserApp(callApp, apps)) return t('Navigateur');
  return callAppShortName(callApp, null, apps);
}

/**
 * Identifiant d'une app ajoutée : nom en minuscules, sans accents ni espaces
 * (« Google Chat » → « google-chat »), rendu unique parmi `taken`.
 */
export function callAppId(name: string, taken: Iterable<string>): string {
  const base =
    name
      .normalize('NFD')
      .replace(/[\u0300-\u036f]/g, '')
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-+|-+$/g, '') || 'app';
  const used = new Set(taken);
  if (!used.has(base)) return base;
  let n = 2;
  while (used.has(`${base}-${n}`)) n++;
  return `${base}-${n}`;
}

/** Préfixes de bundle saisis (séparés par des virgules ou des espaces), dédoublonnés. */
export function parseBundles(text: string): string[] {
  return [...new Set(text.split(/[\s,;]+/).map((b) => b.trim()).filter(Boolean))];
}

/**
 * Identifiant plausible. macOS : bundle « com.example.app ». Linux : nom d'exécutable
 * (« zoom », « teams-for-linux ») ou identifiant Flatpak (« us.zoom.Zoom »). Windows: executable
 * file name (« zoom.exe », « ms-teams »).
 */
export function isValidBundle(b: string, p: Platform = currentPlatform): boolean {
  if (p === 'linux' || p === 'windows') return /^[A-Za-z0-9][A-Za-z0-9._+-]*$/.test(b);
  return /^[A-Za-z0-9][A-Za-z0-9-]*(\.[A-Za-z0-9][A-Za-z0-9-]*)+$/.test(b);
}

/** État en direct d'un cœur plus ancien (`teams_call`) ramené au contrat actuel (`call`). */
export function normalizeLiveState(input: LiveState): LiveState {
  if (input.call && typeof input.mic_muted === 'boolean') return input;
  // Cœur plus ancien : pas de `mic_muted`.
  const s: LiveState = { ...input, mic_muted: input.mic_muted ?? false };
  if (s.call) return s;
  const legacy = (s as unknown as { teams_call?: { active: boolean; title: string | null } }).teams_call;
  const { teams_call: _old, ...rest } = s as LiveState & { teams_call?: unknown };
  void _old;
  return {
    ...rest,
    call: legacy?.active
      ? { active: true, app: 'teams', app_name: 'Microsoft Teams', title: legacy.title ?? null }
      : { active: false, app: null, app_name: null, title: null },
  };
}

/** Réglages d'un cœur plus ancien (`auto_detect_teams`, sans `call_apps`) ramenés au contrat actuel. */
/** Message d'information par défaut (identique au cœur : `DEFAULT_CONSENT_MESSAGE`). */
export const DEFAULT_CONSENT_MESSAGE =
  "Pour information : j\'utilise Sténo pour transcrire cette réunion et en préparer un compte rendu. La transcription reste sur mon ordinateur ; un assistant IA s\'en sert pour rédiger le compte rendu. Dites-le-moi si vous préférez que je ne transcrive pas.";
/** English version of `DEFAULT_CONSENT_MESSAGE`. */
export const DEFAULT_CONSENT_MESSAGE_EN =
  'For your information: I am using Sténo to transcribe this meeting and prepare its minutes. The transcript stays on my computer; an AI assistant uses it to write the minutes. Let me know if you would rather I did not transcribe.';

/** Default consent message in the interface language. */
export function defaultConsentMessage(lang: string = i18n.lang): string {
  return lang === 'en' ? DEFAULT_CONSENT_MESSAGE_EN : DEFAULT_CONSENT_MESSAGE;
}

/**
 * Consent message to show and copy. The core saves the French default on first launch, so a
 * message that is empty or still one of the defaults (never edited) follows the interface
 * language; an edited message is kept as is.
 */
export function consentMessage(saved: string | null | undefined, lang?: string | null): string {
  const m = saved?.trim() ?? '';
  // Language of the meeting's project (French or English default only), else the interface's.
  const l = lang === 'en' || lang === 'fr' ? lang : undefined;
  return !m || m === DEFAULT_CONSENT_MESSAGE || m === DEFAULT_CONSENT_MESSAGE_EN ? defaultConsentMessage(l) : (saved as string);
}

/** Settings with a never-edited consent message shown in the interface language. */
export function withLocalizedConsent(s: Settings): Settings {
  if (!s.privacy) return s;
  const m = consentMessage(s.privacy.consent_message);
  return m === s.privacy.consent_message ? s : { ...s, privacy: { ...s.privacy, consent_message: m } };
}

export const DEFAULT_REPORT_SETTINGS = { default_template: 'standard', ask_context_on_stop: true, auto_summary: false, context_delay_s: 60, templates: [] };

export function normalizeSettings(input: Settings): Settings {
  let s = normalizeAgentSettings(input);
  // Cœur plus ancien : pas de formats de compte rendu.
  if (!s.report) s = { ...s, report: { ...DEFAULT_REPORT_SETTINGS, templates: [] } };
  // Cœur plus ancien : pas de message d'information aux participants.
  if (s.privacy && (s.privacy.consent_reminder === undefined || s.privacy.consent_message === undefined))
    s = {
      ...s,
      privacy: {
        ...s.privacy,
        consent_reminder: s.privacy.consent_reminder ?? true,
        consent_message: s.privacy.consent_message || DEFAULT_CONSENT_MESSAGE,
      },
    };
  // Périphériques (cœur plus ancien) : `null` = défaut du système.
  if (s.audio && (s.audio.input_device === undefined || s.audio.input_device_name === undefined))
    s = { ...s, audio: { ...s.audio, input_device: s.audio.input_device ?? null, input_device_name: s.audio.input_device_name ?? null } };
  if (s.voice && s.voice.feedback_device === undefined) s = { ...s, voice: { ...s.voice, feedback_device: null } };
  const audio = s.audio as Settings['audio'] & { auto_detect_teams?: boolean };
  if (audio.auto_detect_calls !== undefined && Array.isArray(audio.call_apps) && audio.auto_detect_teams === undefined) return s;
  const { auto_detect_teams, ...rest } = audio;
  return {
    ...s,
    audio: {
      ...rest,
      auto_detect_calls: audio.auto_detect_calls ?? auto_detect_teams ?? true,
      call_apps: Array.isArray(audio.call_apps) ? audio.call_apps : defaultCallApps(),
    },
  };
}

const KEY_GLYPH: Record<string, string> = {
  ctrl: '⌃',
  control: '⌃',
  alt: '⌥',
  option: '⌥',
  opt: '⌥',
  shift: '⇧',
  cmd: '⌘',
  command: '⌘',
  meta: '⌘',
  super: '⌘',
  cmdorctrl: '⌘',
  commandorcontrol: '⌘',
  space: 'Espace',
  enter: '↩',
  return: '↩',
  escape: '⎋',
  esc: '⎋',
};
const ORDER = ['⌃', '⌥', '⇧', '⌘'];

/** Libellés Linux et Windows des touches, dans l'ordre usuel. */
const KEY_NAME: Record<string, string> = {
  ctrl: 'Ctrl',
  control: 'Ctrl',
  cmdorctrl: 'Ctrl',
  commandorcontrol: 'Ctrl',
  alt: 'Alt',
  option: 'Alt',
  opt: 'Alt',
  shift: 'Maj',
  cmd: 'Super',
  command: 'Super',
  meta: 'Super',
  super: 'Super',
  space: 'Espace',
  enter: 'Entrée',
  return: 'Entrée',
  escape: 'Échap',
  esc: 'Échap',
};
const NAME_ORDER = ['Ctrl', 'Alt', 'Maj', 'Super'];
/** Noms de touches traduits à l'affichage. */
const TRANSLATED_KEYS = [tk('Maj'), tk('Super'), tk('Espace'), tk('Entrée'), tk('Échap')];

/**
 * Whether the app's global shortcuts do something: not under Wayland, nor when the app could not
 * register them (`global_shortcuts === false`). Unknown (`null`, older core, macOS): assumed usable.
 */
export function globalShortcutsUsable(p: Pick<Permissions, 'session' | 'global_shortcuts'> | null | undefined): boolean {
  return p?.global_shortcuts !== false && p?.session !== 'wayland';
}

/**
 * « Ctrl+Alt+S » → « ⌃⌥S » sur Mac (notation macOS, modificateurs dans l'ordre d'Apple),
 * « Ctrl+Alt+S » sous Linux et Windows (noms traduits : « Maj », « Espace »… ; the Super key is
 * « Win » on Windows).
 */
export function formatShortcut(accel: string | null | undefined, p: Platform = currentPlatform): string {
  if (!accel?.trim()) return '';
  const parts = accel.split('+').map((x) => x.trim()).filter(Boolean);
  if (p === 'linux' || p === 'windows') {
    const mods: string[] = [];
    let key = '';
    for (const x of parts) {
      const n = KEY_NAME[x.toLowerCase()];
      if (n && NAME_ORDER.includes(n)) {
        if (!mods.includes(n)) mods.push(n);
      } else key = n ?? (x.length === 1 ? x.toUpperCase() : x);
    }
    mods.sort((a, b) => NAME_ORDER.indexOf(a) - NAME_ORDER.indexOf(b));
    const label = (k: string) => (k === 'Super' && p === 'windows' ? 'Win' : TRANSLATED_KEYS.includes(k) ? t(k) : k);
    return [...mods, key].filter(Boolean).map(label).join('+');
  }
  const mods: string[] = [];
  let key = '';
  for (const x of parts) {
    const g = KEY_GLYPH[x.toLowerCase()];
    if (g && ORDER.includes(g)) {
      if (!mods.includes(g)) mods.push(g);
    } else key = g ?? (x.length === 1 ? x.toUpperCase() : x);
  }
  mods.sort((a, b) => ORDER.indexOf(a) - ORDER.indexOf(b));
  const space = key === 'Espace';
  const k = space ? t('Espace') : key;
  return mods.join('') + (space && mods.length ? ` ${k}` : k);
}

/**
 * Voice stop phrase: « Sténo, arrête l’écoute » / "Sténo, stop listening". Among the configured
 * stop verbs, a built-in one of the interface language comes first (the default list holds both
 * languages, French first); otherwise the first configured verb, then the language's default.
 */
export function stopPhrase(wakeWord: string | null | undefined, verbs?: Partial<VoiceVerbs> | null): string {
  return voicePhrase(wakeWord, verbs?.stop, STOP_VERBS);
}

/** Voice search phrase: « Sténo, cherche » / "Sténo, search", chosen like `stopPhrase`. */
export function searchPhrase(wakeWord: string | null | undefined, verbs?: Partial<VoiceVerbs> | null): string {
  return voicePhrase(wakeWord, verbs?.search, SEARCH_VERBS);
}

/** Voice note phrase: « Sténo, note » / "Sténo, take a note", chosen like `stopPhrase`. */
export function notePhrase(wakeWord: string | null | undefined, verbs?: Partial<VoiceVerbs> | null): string {
  return voicePhrase(wakeWord, verbs?.note, NOTE_VERBS);
}

function voicePhrase(wakeWord: string | null | undefined, verbs: string[] | undefined, builtin: Record<Lang, string[]>): string {
  const w = wakeWord?.trim() || 'Sténo';
  const configured = (verbs ?? []).map((x) => x.trim().replace(/'/g, '’')).filter(Boolean);
  const own = builtin[i18n.lang];
  const v = configured.find((x) => own.includes(x.toLowerCase())) ?? configured[0] ?? own[0];
  return `${w}, ${v}`;
}
