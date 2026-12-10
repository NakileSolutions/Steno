// Couche d'accès au backend : commandes Tauri (docs/contracts.md §5) et événements.
// Trois modes :
//  - Tauri (l'app) : `invoke` / `listen` de Tauri ;
//  - HTTP (`?backend=http` dans l'URL, servi par `steno serve`) : POST /api/invoke/<commande>
//    et un flux SSE /api/events, même origine ; les opérations de fenêtre sont sans effet ;
//  - sinon (navigateur seul) : le faux backend en mémoire `mock.ts`.

import type {
  Action, ActionFilter, AgentInfo, AudioDevices, Connector, Decision, DoctorItem, EventMap, EventName,
  LiveState, Meeting, MeetingAudio, MeetingDetail, MeetingFilter, MeetingSummary, ModelInfo, Note, Repo, Report,
  Permissions, PermissionKind, Request, SearchHit, Segment, Settings, TestAgentResult, VariantCheck, WakeCheck, WakeDetect, WakeText,
  ContextFile, MeetingContext, ReportTemplate, TemplateDraft, SkillStatus, UpdateStatus, Participant, PrepAnswer, Upcoming,
  ProjectBrief, ProjectDetail, ProjectFile, ProjectReport, ProjectSettings, ProjectSuggestion, ProjectSummary,
  AgentCapabilities, LocalModelStatus, ImportOutcome, OpenedMeetingFile, SharePreview, BulkOutcome,
  ProjectFilePreview, ProjectFileExport, ProjectImportOutcome, MergeOutcome,
  ShareSelection, SelectionShare, SelectionArchive, SavedSelectionArchive, ArchivePreview, ArchiveImportOutcome, Extract,
  RecordingImport, RecordingPreview,
} from './types';
import { normalizeLiveState, normalizeSettings } from './listening';
import { ApiError, apiError } from './errors';
import { t } from './i18n.svelte';

export type Unlisten = () => void;

export interface Backend {
  invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T>;
  listen<K extends EventName>(name: K, cb: (payload: EventMap[K]) => void): Promise<Unlisten>;
  /** Affiche la fenêtre principale (depuis le panneau de barre de menu) et y ouvre `route`. */
  openMain(route?: string): Promise<void>;
  /** Masque la fenêtre courante (panneau de barre de menu). */
  hideCurrent(): Promise<void>;
  /** Ouvre un lien http(s) dans le navigateur du système. */
  openExternal(url: string): Promise<void>;
  /**
   * Address the player reads a meeting's kept audio from (D-004): the app's `stenoaudio:` scheme,
   * `steno serve`'s `/api/audio/<id>` with its token, or a generated sound in the fake backend.
   * Never the audio itself through a command.
   */
  audioUrl(meetingId: string): Promise<string>;
  /**
   * HTTP backend only: `cb` runs each time the event stream comes back after a drop, when
   * events may have been missed. The Tauri and fake backends never lose their events.
   */
  onReconnect?(cb: () => void): Unlisten;
}

/** What `import_recording` takes besides the path. */
export type RecordingImportOptions = {
  title?: string;
  startedAt?: string;
  projectId?: number | null;
  confidential?: boolean;
  context?: string;
};

export const isTauri: boolean = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

/** Mode backend HTTP (`?backend=http`) : tests e2e réels et développement sans Tauri. */
export const isHttp: boolean =
  !isTauri && typeof location !== 'undefined' && new URLSearchParams(location.search).get('backend') === 'http';

/** Code d'une réponse HTTP en échec (`{"error": "…", "code": "…"}`), s'il y en a un. */
export function httpErrorCode(body: string): string | null {
  try {
    const j = JSON.parse(body) as unknown;
    if (j && typeof j === 'object' && typeof (j as { code?: unknown }).code === 'string') return (j as { code: string }).code;
  } catch {
    // Corps non JSON.
  }
  return null;
}

/** Message d'erreur d'une réponse HTTP en échec : `{"error": "…"}`, sinon le texte brut ou le statut. */
export function httpErrorMessage(status: number, body: string): string {
  try {
    const j = JSON.parse(body) as unknown;
    if (j && typeof j === 'object' && typeof (j as { error?: unknown }).error === 'string') return (j as { error: string }).error;
    if (typeof j === 'string' && j) return j;
  } catch {
    // Corps non JSON.
  }
  return body.trim() || t('Erreur {status} du serveur Sténo.', { status });
}

/**
 * API token of `steno serve`: `?token=` in the address it prints at start. Kept for the tab's
 * session and removed from the address bar, so a reload or a route change keeps working and
 * the token does not linger in the history. Empty when absent (Playwright sends it as a header).
 */
export function httpToken(): string {
  if (typeof location === 'undefined') return '';
  const key = 'steno.serveToken';
  const url = new URL(location.href);
  const fromUrl = url.searchParams.get('token');
  if (fromUrl) {
    try {
      sessionStorage.setItem(key, fromUrl);
    } catch {
      // Storage unavailable: the token still works until the page is reloaded.
    }
    url.searchParams.delete('token');
    try {
      history.replaceState(history.state, '', url.toString());
    } catch {
      // Address bar left as is.
    }
    return fromUrl;
  }
  try {
    return sessionStorage.getItem(key) ?? '';
  } catch {
    return '';
  }
}

export function httpBackend(base = '', token = httpToken()): Backend {
  const tokenHeader: Record<string, string> = token ? { 'X-Steno-Token': token } : {};
  // Commandes traitées dans la page : pas de boîte de dialogue native hors de Tauri.
  const local: Record<string, () => unknown> = { pick_folder: () => null, pick_recording: () => null };

  // Une seule connexion SSE, ouverte au premier abonnement ; un écouteur par nom d'événement.
  const subs = new Map<string, Set<(p: unknown) => void>>();
  let es: EventSource | null = null;
  // The stream dropped since it last opened: the next `open` is a reconnection.
  let lost = false;
  const reconnectHooks = new Set<() => void>();
  const dispatch = (name: string, payload: unknown) => {
    subs.get(name)?.forEach((cb) => {
      try {
        cb(payload);
      } catch (e) {
        console.error(e);
      }
    });
  };
  const attach = (name: string) => {
    es?.addEventListener(name, (e) => {
      let payload: unknown = null;
      try {
        payload = JSON.parse((e as MessageEvent<string>).data || 'null');
      } catch {
        return;
      }
      dispatch(name, payload);
    });
  };
  // Events sent while the stream was down are lost: each state event someone listens to is
  // read again and dispatched, `steno://meetings` makes the lists reload, and the screens that
  // keep their own copy (a meeting's transcript, an open answer) reload it in `onReconnect`.
  const resync = () => {
    for (const [name, cmd] of RESYNC_STATE) {
      if (subs.get(name)?.size) backend.invoke(cmd).then((s) => dispatch(name, s)).catch(() => {});
    }
    dispatch('steno://meetings', null);
    reconnectHooks.forEach((cb) => {
      try {
        cb();
      } catch (e) {
        console.error(e);
      }
    });
  };
  const ensureSource = () => {
    if (es) return;
    // `EventSource` cannot send headers: the token goes in the query string.
    es = new EventSource(`${base}/api/events${token ? `?token=${encodeURIComponent(token)}` : ''}`);
    // The browser retries on its own after a drop (one `error` per failed attempt).
    es.addEventListener('error', () => (lost = true));
    es.addEventListener('open', () => {
      // First connection: every subscriber has just loaded its own state.
      if (!lost) return;
      lost = false;
      resync();
    });
    for (const name of subs.keys()) attach(name);
  };

  const backend: Backend = {
    async invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
      if (cmd in local) return local[cmd]() as T;
      let res: Response;
      try {
        res = await fetch(`${base}/api/invoke/${encodeURIComponent(cmd)}`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json', ...tokenHeader },
          body: JSON.stringify(args ?? {}),
        });
      } catch {
        throw new Error(t('Serveur Sténo injoignable.'));
      }
      const text = await res.text();
      if (!res.ok) throw new ApiError(httpErrorMessage(res.status, text), httpErrorCode(text));
      return (text ? JSON.parse(text) : null) as T;
    },
    async listen(name, cb) {
      let set = subs.get(name);
      if (!set) {
        subs.set(name, (set = new Set()));
        if (es) attach(name);
      }
      ensureSource();
      const fn = cb as (p: unknown) => void;
      set.add(fn);
      return () => set!.delete(fn);
    },
    // Une seule page dans le navigateur : « ouvrir la fenêtre principale » revient à y naviguer.
    async openMain(route) {
      if (route) location.hash = '#' + route;
      else if (location.hash.startsWith('#/tray')) location.hash = '#/meetings';
    },
    async hideCurrent() {},
    async openExternal(url) {
      window.open(url, '_blank', 'noopener,noreferrer');
    },
    async audioUrl(meetingId) {
      // An `<audio>` element sends no custom header: the token goes in the query string.
      return `${base}/api/audio/${encodeURIComponent(meetingId)}${token ? `?token=${encodeURIComponent(token)}` : ''}`;
    },
    onReconnect(cb) {
      reconnectHooks.add(cb);
      return () => reconnectHooks.delete(cb);
    },
  };
  return backend;
}

/** State events the HTTP backend reads again after the stream reconnects, with their command. */
const RESYNC_STATE: [EventName, string][] = [
  ['steno://live', 'live_state'],
  ['steno://settings', 'get_settings'],
  ['steno://update', 'get_update_status'],
];

async function tauriBackend(): Promise<Backend> {
  const core = await import('@tauri-apps/api/core');
  const ev = await import('@tauri-apps/api/event');
  const win = await import('@tauri-apps/api/window');
  return {
    invoke: (cmd, args) => core.invoke(cmd, args),
    listen: (name, cb) => ev.listen(name, (e) => cb(e.payload as never)),
    async openMain(route) {
      // Rust side: the main window is shown with the Dock icon and the ⌘Tab entry
      // ("Regular" activation policy), which the WebView window API cannot do.
      await core.invoke('open_main', route ? { route } : {});
      // Only the menu bar panel may hide itself (`capabilities/tray.json`): the core hides the
      // island when the main window comes forward.
      const current = win.getCurrentWindow();
      if (current.label === 'tray') await current.hide();
    },
    async hideCurrent() {
      const current = win.getCurrentWindow();
      if (current.label === 'tray') await current.hide();
    },
    async audioUrl(meetingId) {
      return core.convertFileSrc(meetingId, 'stenoaudio');
    },
    async openExternal(url) {
      try {
        const opener = await import('@tauri-apps/plugin-opener');
        await opener.openUrl(url);
      } catch {
        // Plugin absent ou refusé : on ne navigue jamais dans la WebView.
      }
    },
  };
}

const backendPromise: Promise<Backend> = isTauri
  ? tauriBackend()
  : isHttp
    ? Promise.resolve(httpBackend())
    : import('./mock').then((m) => m.createMockBackend());

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const b = await backendPromise;
  try {
    return await b.invoke<T>(cmd, args);
  } catch (e) {
    // Les erreurs du backend sont des chaînes dans la langue de l'interface ; certaines ont un code.
    throw apiError(e);
  }
}

/** Abonnement à un événement `steno://…`. Renvoie une fonction de désabonnement synchrone. */
export function onEvent<K extends EventName>(name: K, cb: (payload: EventMap[K]) => void): Unlisten {
  let un: Unlisten | null = null;
  let cancelled = false;
  backendPromise
    .then((b) => b.listen(name, cb))
    .then((u) => {
      if (cancelled) u();
      else un = u;
    })
    .catch(() => {});
  return () => {
    cancelled = true;
    un?.();
  };
}

/**
 * Runs `cb` each time the event stream comes back after a drop (HTTP backend only): a screen
 * that keeps state fed by individual events (`steno://segment`, `steno://request`) reloads it
 * there. Never called on the first connection. Returns a synchronous unsubscribe function.
 */
export function onResync(cb: () => void): Unlisten {
  let un: Unlisten | undefined;
  let cancelled = false;
  backendPromise
    .then((b) => {
      const u = b.onReconnect?.(cb);
      if (cancelled) u?.();
      else un = u;
    })
    .catch(() => {});
  return () => {
    cancelled = true;
    un?.();
  };
}

export async function openMain(route?: string): Promise<void> {
  return (await backendPromise).openMain(route);
}
export async function hideCurrent(): Promise<void> {
  return (await backendPromise).hideCurrent();
}
export async function openExternal(url: string): Promise<void> {
  if (!/^https?:\/\//i.test(url)) return;
  return (await backendPromise).openExternal(url);
}

/** `start_meeting` arguments, in camelCase like every Tauri command (`inPerson`, `projectId`). */
export function startMeetingArgs(title?: string, inPerson = false, projectId?: number | null): Record<string, unknown> {
  return { ...(title ? { title } : {}), ...(inPerson ? { inPerson: true } : {}), ...(projectId ? { projectId } : {}) };
}

/**
 * Largest document attached to a meeting or a project: the core's `context::MAX_FILE_BYTES`
 * (crates/steno-core/src/context/mod.rs, contract §5, 20 MB). The core stays the authority;
 * checking here first spares the WebView from reading and base64-encoding a file it would
 * refuse anyway. `document-size.test.ts` keeps both values equal.
 */
export const MAX_DOCUMENT_BYTES = 20 * 1024 * 1024;

/** Refuses a document over `MAX_DOCUMENT_BYTES` before it is read, with the core's message. */
function checkDocumentSize(file: File): void {
  if (file.size > MAX_DOCUMENT_BYTES) {
    throw new ApiError(t('« {name} » dépasse {n} Mo', { name: file.name, n: MAX_DOCUMENT_BYTES / 1024 / 1024 }));
  }
}

/** Contenu d'un fichier en base64 (sans l'en-tête `data:`). */
export async function fileBase64(file: Blob): Promise<string> {
  const bytes = new Uint8Array(await file.arrayBuffer());
  let bin = '';
  for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(bin);
}

export const api = {
  // Direct
  liveState: () => call<LiveState>('live_state').then(normalizeLiveState),
  startMeeting: (title?: string, inPerson = false, projectId?: number | null) =>
    call<Meeting>('start_meeting', startMeetingArgs(title, inPerson, projectId)),
  stopMeeting: () => call<null>('stop_meeting'),
  /** The meeting whose window after a stop is to be shown, once. */
  takeStopPrompt: () => call<string | null>('take_stop_prompt'),
  /** Listens to a stopped meeting again, while `MeetingContext.resumable_until` allows it. */
  resumeStoppedMeeting: (id: string) => call<Meeting>('resume_stopped_meeting', { id }),
  setAside: (on: boolean) => call<null>('set_aside', { on }),
  setMicMuted: (on: boolean) => call<null>('set_mic_muted', { on }),
  setLiveConfidential: (on: boolean) => call<null>('set_live_confidential', { on }),

  // Demandes
  ask: (query: string, meetingId?: string) =>
    call<Request>('ask', meetingId ? { query, meetingId } : { query }),
  /** Question sur l'historique ; `projectId` : sur les réunions de ce projet seulement. */
  askHistory: (query: string, projectId?: number) => call<Request>('ask_history', projectId ? { query, projectId } : { query }),
  cancelRequest: (id: string) => call<null>('cancel_request', { id }),
  recentRequests: (limit: number) => call<Request[]>('recent_requests', { limit }),

  // Réunions
  listMeetings: (filter: MeetingFilter = {}) => call<MeetingSummary[]>('list_meetings', { filter }),
  getMeeting: (id: string) => call<MeetingDetail>('get_meeting', { id }),
  getTranscript: (id: string, includePrivate: boolean) =>
    call<Segment[]>('get_transcript', { id, includePrivate }),
  getReportVersion: (id: string, version: number) => call<Report>('get_report_version', { id, version }),
  renameMeeting: (id: string, title: string) => call<null>('rename_meeting', { id, title }),
  setConfidential: (id: string, on: boolean) => call<null>('set_confidential', { id, on }),
  /** Whether the meeting keeps its audio (D-004): its state, size, length and cuts, never the audio. */
  getMeetingAudio: (id: string) => call<MeetingAudio>('get_meeting_audio', { id }),
  /** Keeps the meeting's audio, or deletes it at once (« Supprimer l'audio »). */
  setKeepAudio: (id: string, on: boolean) => call<MeetingAudio>('set_keep_audio', { id, on }),
  /** Address of the meeting's kept audio for the player. */
  meetingAudioUrl: async (id: string) => (await backendPromise).audioUrl(id),
  deleteMeeting: (id: string) => call<null>('delete_meeting', { id }),
  /** What deleting these meetings would delete and leave out (live, planned…); nothing is deleted. */
  previewDeleteMeetings: (ids: string[]) => call<BulkOutcome<string>>('preview_delete_meetings', { ids }),
  /** Deletes these meetings; those that cannot be are left out, with the reason. */
  deleteMeetings: (ids: string[]) => call<BulkOutcome<string>>('delete_meetings', { ids }),
  renameSpeaker: (meetingId: string, label: string, displayName: string) =>
    call<null>('rename_speaker', { meetingId, label, displayName }),
  addNote: (meetingId: string, text: string) => call<Note>('add_note', { meetingId, text }),
  updateNote: (id: number, text: string) => call<null>('update_note', { id, text }),
  deleteNote: (id: number) => call<null>('delete_note', { id }),
  /** "Mark this moment" in the meeting being listened to (`meetingId`: the live meeting by default). */
  markMoment: (meetingId?: string) => call<Note>('mark_moment', { meetingId: meetingId ?? null }),
  // Extracts (issue #947): saved passages of a transcript.
  /** A meeting's extracts, or a project's, or all of them. */
  listExtracts: (filter: { meetingId?: string; projectId?: number } = {}) =>
    call<Extract[]>('list_extracts', { ...(filter.meetingId ? { meetingId: filter.meetingId } : {}), ...(filter.projectId ? { projectId: filter.projectId } : {}) }),
  /** Saves sentences (never an aside), or the passage around a marked moment (`noteId`), as an extract. */
  createExtract: (meetingId: string, from: { segmentIds: number[] } | { noteId: number }, title?: string) =>
    call<Extract>('create_extract', { meetingId, ...from, ...(title?.trim() ? { title } : {}) }),
  /** Changes an extract's title or comment (empty: none). */
  renameExtract: (id: number, title: string) => call<Extract>('rename_extract', { id, title }),
  deleteExtract: (id: number) => call<null>('delete_extract', { id }),
  /** The extract as text with its context line, or as Markdown. */
  exportExtract: (id: number, format: 'txt' | 'markdown') => call<string>('export_extract', { id, format }),
  /** App: "Save as…" window, then the text or Markdown file written by the core; the path, or null if cancelled. */
  saveExtract: (id: number, format: 'txt' | 'markdown') => call<string | null>('save_extract', { id, format }),
  /** The extract as a `.steno` file (base64), protected by `password` when one is given. */
  exportExtractFile: (id: number, password?: string) => call<string>('export_extract_file', { id, ...(password ? { password } : {}) }),
  /** App: "Save as…" window, then the extract's `.steno` file written by the core; the path, or null if cancelled. */
  saveExtractFile: (id: number, password?: string) => call<string | null>('save_extract_file', { id, ...(password ? { password } : {}) }),
  /** App: "Save as…" window, then the extract's audio cut from its meeting's kept audio by the core; the path, or null if cancelled (and outside the app). */
  saveExtractAudio: (id: number) => call<string | null>('save_extract_audio', { id }),
  regenerateReport: (id: string) => call<null>('regenerate_report', { id }),

  // Contexte, documents et format du compte rendu
  getMeetingContext: (id: string) => call<MeetingContext>('get_meeting_context', { id }),
  setMeetingContext: (id: string, text: string, template: string | null) =>
    call<MeetingContext>('set_meeting_context', { id, text, template }),
  /** Joint un fichier choisi dans la page : son contenu part en base64, le texte est extrait par le cœur. */
  addContextFile: async (id: string, file: File) => {
    checkDocumentSize(file);
    return call<ContextFile>('add_context_file', { id, name: file.name, data: await fileBase64(file) });
  },
  deleteContextFile: (fileId: number) => call<null>('delete_context_file', { fileId }),
  listReportTemplates: () => call<ReportTemplate[]>('list_report_templates'),
  stenoSkillStatus: () => call<SkillStatus>('steno_skill_status'),
  /** Copie le skill « Sténo » dans les agents présents et déclare le serveur MCP `steno`. */
  installStenoSkill: () => call<SkillStatus>('install_steno_skill'),
  /** Format proposé par l'agent à partir d'un compte rendu collé (à relire, non enregistré). */
  templateFromExample: (example: string) => call<TemplateDraft>('template_from_example', { example }),
  /** La rédaction du compte rendu part sans attendre la fin du délai de contexte. */
  reportNow: (id: string) => call<null>('report_now', { id }),
  /** Le compte rendu (ou la corrélation) qui attend le quota part tout de suite avec cet agent, cette fois seulement. */
  retryWithAgent: (id: string, agent: string) => call<null>('retry_with_agent', { id, agent }),
  correlate: (id: string) => call<null>('correlate', { id }),
  exportMeeting: (id: string, format: 'markdown' | 'txt' | 'srt' | 'vtt' = 'markdown') =>
    call<string>('export_meeting', format === 'markdown' ? { id } : { id, format }),
  saveExport: (id: string, format: 'markdown' | 'txt' | 'srt' | 'vtt') => call<string | null>('save_export', { id, format }),
  /**
   * The meeting as a `.steno` file (base64), with its transcript (never the asides) when asked,
   * protected by `password` when one is given.
   */
  exportMeetingFile: (id: string, transcript = false, password?: string) =>
    call<string>('export_meeting_file', { id, ...(transcript ? { transcript } : {}), ...(password ? { password } : {}) }),
  /** App: "Save as…" window, then the `.steno` file written by the core; the path, or null if cancelled. */
  saveMeetingFile: (id: string, transcript = false, password?: string) =>
    call<string | null>('save_meeting_file', { id, ...(transcript ? { transcript } : {}), ...(password ? { password } : {}) }),
  /**
   * What a `.steno` file (base64) holds and the local meeting it already is; nothing is written. A
   * protected file without its password fails with the code `password_required`.
   */
  inspectMeetingFile: (data: string, password?: string) =>
    call<SharePreview>('inspect_meeting_file', password ? { data, password } : { data }),
  /** The `.steno` file at `path`, read by the core (bounded): its content and what it holds; nothing is written. */
  openMeetingFile: (path: string, password?: string) =>
    call<OpenedMeetingFile>('open_meeting_file', password ? { path, password } : { path }),
  /** App: the `.steno` files the OS asked Sténo to open since the last call (taken once). */
  takeOpenedFiles: () => call<string[]>('take_opened_files'),
  /** App: the audio or video file picked in the system's dialog; `null` when cancelled, and outside the app. */
  pickRecording: () => call<string | null>('pick_recording'),
  /** What the import window shows of a recording; only its name, size and dates are read. */
  inspectRecording: (path: string) => call<RecordingPreview>('inspect_recording', { path }),
  /** Starts importing a recording; progress comes as `steno://recording-import`. */
  importRecording: (path: string, o: RecordingImportOptions = {}) =>
    call<RecordingImport>('import_recording', {
      path,
      ...(o.title ? { title: o.title } : {}),
      ...(o.startedAt ? { startedAt: o.startedAt } : {}),
      ...(o.projectId != null ? { projectId: o.projectId } : {}),
      confidential: !!o.confidential,
      ...(o.context ? { context: o.context } : {}),
    }),
  cancelRecordingImport: (id: string) => call<null>('cancel_recording_import', { id }),
  /** The import in progress, or the last one since the app started. */
  recordingImport: () => call<RecordingImport | null>('recording_import'),
  /**
   * Imports a `.steno` file (base64), with its password when it is protected; `update`: a newer
   * export of a meeting imported before replaces its content.
   */
  importMeetingFile: (
    data: string,
    options: { projectId?: number | null; confidential?: boolean; update?: boolean; password?: string } = {},
  ) =>
    call<ImportOutcome>('import_meeting_file', {
      data,
      ...(options.password ? { password: options.password } : {}),
      ...(options.projectId ? { projectId: options.projectId } : {}),
      ...(options.confidential ? { confidential: true } : {}),
      ...(options.update ? { update: true } : {}),
    }),
  /**
   * Merges a `.steno` meeting file (base64), with its password when it is protected, into the
   * meeting `meetingId`: what it does not have yet is added, then a new summary is queued.
   */
  mergeMeetingFile: (data: string, meetingId: string, password?: string) =>
    call<MergeOutcome>('merge_meeting_file', password ? { data, meetingId, password } : { data, meetingId }),
  /** What sharing these meetings (or projects) at once would do: how many `.steno` files, what is left out and why. */
  previewShareSelection: (selection: ShareSelection) => call<SelectionShare>('preview_share_selection', { ...selection }),
  /**
   * These meetings (or projects) as a `.zip` of `.steno` files (base64), with the transcripts when
   * asked, each file protected by `password` when one is given.
   */
  exportSelectionArchive: (selection: ShareSelection, transcript = false, password?: string) =>
    call<SelectionArchive>('export_selection_archive', { ...selection, ...(transcript ? { transcript } : {}), ...(password ? { password } : {}) }),
  /** App: "Save as…" window, then the archive written by the core; where and what it holds, or null if cancelled. */
  saveSelectionArchive: (selection: ShareSelection, transcript = false, password?: string) =>
    call<SavedSelectionArchive | null>('save_selection_archive', { ...selection, ...(transcript ? { transcript } : {}), ...(password ? { password } : {}) }),
  /**
   * What a `.zip` of `.steno` files (base64) holds, file by file; nothing is written. An archive
   * holding a protected file, without its password, fails with the code `password_required`.
   */
  inspectArchive: (data: string, password?: string) => call<ArchivePreview>('inspect_archive', password ? { data, password } : { data }),
  /**
   * Imports the files of a `.zip` of `.steno` files (base64): the meetings into `projectId` (none:
   * no project), each project into a new one or the one already imported from it.
   */
  importArchive: (data: string, options: { projectId?: number | null; confidential?: boolean; update?: boolean; password?: string } = {}) =>
    call<ArchiveImportOutcome>('import_archive', {
      data,
      ...(options.password ? { password: options.password } : {}),
      ...(options.projectId ? { projectId: options.projectId } : {}),
      ...(options.confidential ? { confidential: true } : {}),
      ...(options.update ? { update: true } : {}),
    }),
  printWindow: () => call<null>('print_window'),
  /** App: the window is not destroyed while hidden with changes the user has not saved. */
  setUnsavedChanges: (on: boolean) => call<null>('set_unsaved_changes', { on }),
  pauseMeeting: () => call<null>('pause_meeting'),
  resumeMeeting: () => call<null>('resume_meeting'),

  // Recherche, décisions, actions
  /** Recherche plein texte ; `projectId` : dans les réunions de ce projet seulement. */
  search: (query: string, projectId?: number) => call<SearchHit[]>('search', projectId ? { query, projectId } : { query }),
  listActions: (filter: ActionFilter = {}) => call<Action[]>('list_actions', { filter }),
  setActionStatus: (id: number, status: 'open' | 'done') => call<null>('set_action_status', { id, status }),
  listDecisions: (since?: string, projectId?: number) =>
    call<Decision[]>('list_decisions', { ...(since ? { since } : {}), ...(projectId ? { projectId } : {}) }),

  // Projets
  listProjects: (includeArchived = false) => call<ProjectSummary[]>('list_projects', includeArchived ? { includeArchived } : {}),
  getProject: (id: number) => call<ProjectDetail>('get_project', { id }),
  createProject: (name: string) => call<ProjectDetail>('create_project', { name }),
  updateProject: (id: number, name: string, context: string, template: string | null, language: string | null = null) =>
    call<ProjectDetail>('update_project', { id, name, context, template, language }),
  /** Dépôts, connecteurs, corrélation, confidentialité et conservation du projet. */
  setProjectSettings: (id: number, settings: ProjectSettings) => call<ProjectDetail>('set_project_settings', { id, settings }),
  /** Modèle de projet en TOML (sans dépôts, connecteurs, documents ni réunions). */
  exportProject: (id: number) => call<string>('export_project', { id }),
  /** Tout le projet en un document Markdown : contexte, état, actions, décisions, comptes rendus. */
  exportProjectMarkdown: (id: number) => call<string>('export_project_markdown', { id }),
  /** Fusionne `from` dans `into` : réunions, actions, décisions et documents suivent ; `from` est supprimé. */
  mergeProjects: (from: number, into: number) => call<ProjectDetail>('merge_projects', { from, into }),
  /** Crée un projet à partir d'un modèle TOML. */
  importProject: (toml: string) => call<ProjectDetail>('import_project', { toml }),
  /** What the project's `.steno` file would hold now: how many meetings, and those left out. Nothing is written. */
  previewProjectFile: (id: number) => call<ProjectFilePreview>('preview_project_file', { id }),
  /**
   * The project as a `.steno` file (base64) and the meetings left out of it, with the transcripts
   * (never the asides) when asked, protected by `password` when one is given.
   */
  exportProjectFile: (id: number, transcript = false, password?: string) =>
    call<ProjectFileExport>('export_project_file', { id, ...(transcript ? { transcript } : {}), ...(password ? { password } : {}) }),
  /** App: "Save as…" window, then the project's `.steno` file written by the core; the path, or null if cancelled. */
  saveProjectFile: (id: number, transcript = false, password?: string) =>
    call<string | null>('save_project_file', { id, ...(transcript ? { transcript } : {}), ...(password ? { password } : {}) }),
  /**
   * Imports a `.steno` project file (base64), with its password when it is protected: into
   * `projectId` (an existing project), or without it into a new project made of its template.
   * `update`: newer exports of meetings imported before replace their content.
   */
  importProjectFile: (
    data: string,
    options: { projectId?: number | null; confidential?: boolean; update?: boolean; password?: string } = {},
  ) =>
    call<ProjectImportOutcome>('import_project_file', {
      data,
      ...(options.password ? { password: options.password } : {}),
      ...(options.projectId ? { projectId: options.projectId } : {}),
      ...(options.confidential ? { confidential: true } : {}),
      ...(options.update ? { update: true } : {}),
    }),
  /** Fait vérifier les actions en attente du projet par l'agent (lecture seule, en tâche de fond). */
  checkProjectActions: (id: number) => call<null>('check_project_actions', { id }),
  /** Écarte la vérification proposée pour une action (l'action ne change pas). */
  dismissActionCheck: (id: number) => call<null>('dismiss_action_check', { id }),
  /** Fait réécrire l'état du projet par l'agent (en tâche de fond). */
  refreshProjectStatus: (id: number) => call<null>('refresh_project_status', { id }),
  /** Replaces the base context with the agent's proposal, refused if it is no longer `proposal` (the one shown). */
  applyContextProposal: (id: number, proposal: string) => call<ProjectDetail>('apply_context_proposal', { id, proposal }),
  dismissContextProposal: (id: number) => call<null>('dismiss_context_proposal', { id }),
  /** Une décision marquée comme remplacée redevient valable. */
  restoreDecision: (id: number) => call<null>('restore_decision', { id }),
  /** Brief avant une réunion du projet (`meetingId` : la réunion prévue en préparation). Sans IA. */
  /** Rattache (`link`) la série du calendrier d'une réunion à son projet, ou l'en détache. Renvoie le nombre de réunions qui l'ont rejoint. */
  linkCalendarSeries: (meetingId: string, link: boolean) => call<number>('link_calendar_series', { meetingId, link }),
  unlinkCalendarSeries: (series: string) => call<null>('unlink_calendar_series', { series }),
  projectBrief: (id: number, meetingId?: string) => call<ProjectBrief>('project_brief', meetingId ? { id, meetingId } : { id }),
  setProjectArchived: (id: number, on: boolean) => call<null>('set_project_archived', { id, on }),
  deleteProject: (id: number, deleteMeetings = false) => call<null>('delete_project', deleteMeetings ? { id, deleteMeetings } : { id }),
  /** What deleting these projects would delete and leave out, with their meetings' count; nothing is deleted. */
  previewDeleteProjects: (ids: number[], deleteMeetings: boolean) =>
    call<BulkOutcome<number>>('preview_delete_projects', { ids, deleteMeetings }),
  /** Deletes these projects; their meetings are detached, or deleted with `deleteMeetings`. */
  deleteProjects: (ids: number[], deleteMeetings: boolean) => call<BulkOutcome<number>>('delete_projects', { ids, deleteMeetings }),
  addProjectFile: async (id: number, file: File) => {
    checkDocumentSize(file);
    return call<ProjectFile>('add_project_file', { id, name: file.name, data: await fileBase64(file) });
  },
  deleteProjectFile: (fileId: number) => call<null>('delete_project_file', { fileId }),
  listProjectReports: (id: number) => call<ProjectReport[]>('list_project_reports', { id }),
  /** Rattache une réunion à un projet (`null` : la détache). */
  setMeetingProject: (meetingId: string, projectId: number | null) => call<null>('set_meeting_project', { meetingId, projectId }),
  /** Projets proposés à partir de l'historique (rien n'est rattaché). */
  suggestProjects: () => call<ProjectSuggestion[]>('suggest_projects'),
  /** Rattache plusieurs réunions à un projet ; renvoie le nombre de réunions changées. */
  setMeetingsProject: (meetingIds: string[], projectId: number | null) => call<number>('set_meetings_project', { meetingIds, projectId }),
  /** Projet probable d'une réunion qui va démarrer (`title`) ou qui vient de démarrer (`meetingId`). */
  suggestProject: (title?: string | null, meetingId?: string | null) =>
    call<number | null>('suggest_project', { ...(title ? { title } : {}), ...(meetingId ? { meetingId } : {}) }),
  dismissProjectSuggestion: (key: string) => call<null>('dismiss_project_suggestion', { key }),

  // Réglages
  getSettings: () => call<Settings>('get_settings').then(normalizeSettings),
  saveSettings: (settings: Settings) => call<Settings>('save_settings', { settings }).then(normalizeSettings),
  exportSettings: () => call<string>('export_settings'),
  importSettings: (toml: string) => call<Settings>('import_settings', { toml }).then(normalizeSettings),

  // Agents, connecteurs, dépôts
  detectAgents: () => call<AgentInfo[]>('detect_agents'),
  listModels: (provider: string) => call<ModelInfo[]>('list_models', { provider }),
  /** Teste l'agent ; `model` et `effort` vides = défauts du CLI (non transmis). */
  testAgent: (provider: string, model?: string, effort?: string) =>
    call<TestAgentResult>('test_agent', {
      provider,
      ...(model?.trim() ? { model: model.trim() } : {}),
      ...(effort?.trim() ? { effort: effort.trim() } : {}),
    }),
  listConnectors: () => call<Connector[]>('list_connectors'),
  refreshConnectors: () => call<Connector[]>('refresh_connectors'),
  updateConnector: (id: number, useLive: boolean, useCorrelation: boolean) =>
    call<Connector>('update_connector', { id, useLive, useCorrelation }),
  listRepos: () => call<Repo[]>('list_repos'),
  addRepo: (path: string, label?: string) => call<Repo>('add_repo', label ? { path, label } : { path }),
  updateRepo: (repo: Repo) => call<Repo>('update_repo', { repo }),
  removeRepo: (id: number) => call<null>('remove_repo', { id }),
  pickFolder: () => call<string | null>('pick_folder'),

  // Périphériques audio (dernière liste reçue du sidecar ; vide sans sidecar)
  listAudioDevices: () =>
    call<AudioDevices>('list_audio_devices').then((d) => ({ inputs: d?.inputs ?? [], outputs: d?.outputs ?? [] })),

  // Voix
  checkWakeWord: (word: string, strict: boolean) => call<WakeCheck>('check_wake_word', { word, strict }),
  generateVariants: (word: string) => call<VariantCheck>('generate_variants', { word }),
  checkVariants: (word: string, variants: string[]) => call<VariantCheck>('check_variants', { word, variants }),
  wakeDetect: (text: string) => call<WakeDetect>('wake_detect', { text }),
  wakeTestRecord: (seconds: number) => call<WakeText>('wake_test_record', { seconds }),

  // Divers
  doctor: () => call<DoctorItem[]>('doctor'),
  deleteAllData: () => call<null>('delete_all_data'),

  // Permissions macOS et premier lancement
  getPermissions: () => call<Permissions>('get_permissions'),
  requestPermission: (kind: PermissionKind) => call<null>('request_permission', { kind }),
  openPermissionSettings: (kind: PermissionKind) => call<null>('open_permission_settings', { kind }),
  completeOnboarding: () => call<null>('complete_onboarding'),
  deleteSegment: (id: number) => call<null>('delete_segment', { id }),

  // Préparation des réunions (phase 3)
  upcoming: (days = 7) => call<Upcoming>('upcoming', { days }),
  planMeeting: (title: string, scheduledAt: string, eventId?: string | null) =>
    call<Meeting>('plan_meeting', eventId ? { title, scheduledAt, eventId } : { title, scheduledAt }),
  startPlanned: (id: string, inPerson = false) => call<Meeting>('start_planned', inPerson ? { id, inPerson } : { id }),
  getParticipants: (id: string) => call<Participant[]>('get_participants', { id }),
  setParticipants: (id: string, participants: Participant[]) => call<Participant[]>('set_participants', { id, participants }),
  prepareQuestions: (id: string) => call<string[]>('prepare_questions', { id }),
  prepareApply: (id: string, answers: PrepAnswer[]) => call<MeetingContext>('prepare_apply', { id, answers }),

  // IA locale (comptes rendus seulement)
  /** Ce que permettent les agents des réglages : l'IA locale seule ne répond à aucune question. */
  agentCapabilities: () => call<AgentCapabilities>('agent_capabilities'),
  /** Catalogue des modèles locaux, celui choisi, ce que cette machine peut faire tourner. */
  localModelStatus: () => call<LocalModelStatus>('local_model_status'),
  /** Télécharge un modèle du catalogue (avancement : `steno://local-model`). */
  downloadLocalModel: (id: string) => call<LocalModelStatus>('download_local_model', { id }),
  /** Supprime le fichier d'un modèle local, ou arrête son téléchargement. */
  deleteLocalModel: (id: string) => call<LocalModelStatus>('delete_local_model', { id }),

  // Mises à jour
  getUpdateStatus: () => call<UpdateStatus>('get_update_status'),
  checkUpdate: () => call<UpdateStatus>('check_update'),
  /** `prebuilt`: replace a build from source with the verified prebuilt release (after the user confirmed). */
  installUpdate: (prebuilt = false) => call<null>('install_update', { prebuilt }),
  restartApp: () => call<null>('restart_app'),
};
