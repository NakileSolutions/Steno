// Faux backend en mémoire : utilisé automatiquement hors de Tauri (développement, captures).
// Il imite les commandes et les événements de docs/contracts.md §5.

import type { Backend, Unlisten } from './api';
import type {
  Action, ActionFilter, DoctorItem, EventMap, EventName, LiveState, Meeting, MeetingAudio, MeetingDetail,
  MeetingFilter, MeetingSummary, Note, Repo, Request, SearchHit, Segment, Settings,
  PermissionKind, PermissionValue, VariantCheck, WakeCheck, WakeDetect,
  ContextFile, MeetingContext, ReportTemplate, SkillStatus, UpdateStatus, Participant, UpcomingEvent,
  ProjectDetail, ProjectFile, ProjectReport, ProjectSuggestion, ProjectSummary, LocalDownload, LocalModelStatus,
  ImportOutcome, MeetingImport, Report, ReportRef, SharePreview, BulkOutcome,
  LeftOutMeeting, ProjectFileExport, ProjectFilePreview, ProjectImportOutcome, MergeCandidate, MergeOutcome,
  ArchiveFileOutcome, ArchiveFilePreview, ArchiveImportOutcome, ArchivePreview, SelectionArchive, SelectionShare, Extract,
  RecordingImport, RecordingPreview,
} from './types';
import {
  LIVE_SCRIPT, TEAMS_TITLE, defaultSettings, iso, nextIds, seedAgents, seedAudioDevices, seedConnectors,
  seedHistoryRequests, seedLocalModels, seedMeetings, seedModels, seedRepos, type MeetingStore, MOCK_BUILTIN_TEMPLATES,
} from './mock-data';
import { detectWake, fold } from './wake';
import { effortLabel, normalizeAgentSettings } from './agents';
import { isLinux, isWindows } from './platform';

// Skill « Sténo » simulé : pas encore installé.
// `?mcpStale`: Claude Code runs a former `steno` (moved or deleted), and OpenCode is present.
const mcpStale = typeof location !== 'undefined' && new URLSearchParams(location.search).has('mcpStale');
const skillStatus: SkillStatus = {
  targets: [
    { agents: 'Claude Code', path: '~/.claude/skills/steno', state: 'missing' },
    { agents: 'Codex, Gemini CLI, OpenCode…', path: '~/.agents/skills/steno', state: 'missing' },
  ],
  mcp: [mcpStale ? { agent: 'Claude Code', registered: false, stale: '/opt/old/steno mcp' } : { agent: 'Claude Code', registered: false }],
  manual: mcpStale ? ['OpenCode'] : [],
  cli: '~/.local/bin/steno',
};

// Réglages simulés conservés dans l'onglet (rechargement de la page) ; jamais requis.
const SETTINGS_KEY = 'steno-mock-settings';
function loadSettings(): Settings {
  try {
    const raw = sessionStorage.getItem(SETTINGS_KEY);
    if (raw) return normalizeAgentSettings({ ...defaultSettings(), ...(JSON.parse(raw) as Settings) });
  } catch {
    // Stockage indisponible ou illisible : réglages par défaut.
  }
  return defaultSettings();
}
function storeSettings(s: Settings) {
  try {
    sessionStorage.setItem(SETTINGS_KEY, JSON.stringify(s));
  } catch {
    // Stockage indisponible : les réglages restent en mémoire.
  }
}

const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));
const clone = <T>(v: T): T => structuredClone(v);

/** A silent 8 kHz WAV of `seconds`, for the player of the fake backend (no real audio here). */
function silentWavUrl(seconds: number): string {
  const n = Math.max(1, Math.round(seconds * 8_000));
  const buf = new ArrayBuffer(44 + n);
  const v = new DataView(buf);
  const text = (at: number, str: string) => [...str].forEach((c, i) => v.setUint8(at + i, c.charCodeAt(0)));
  text(0, 'RIFF');
  v.setUint32(4, 36 + n, true);
  text(8, 'WAVEfmt ');
  v.setUint32(16, 16, true);
  v.setUint16(20, 1, true);
  v.setUint16(22, 1, true);
  v.setUint32(24, 8_000, true);
  v.setUint32(28, 8_000, true);
  v.setUint16(32, 1, true);
  v.setUint16(34, 8, true);
  text(36, 'data');
  v.setUint32(40, n, true);
  new Uint8Array(buf, 44).fill(128);
  return URL.createObjectURL(new Blob([buf], { type: 'audio/wav' }));
}

// Excerpt of the core list (`crates/steno-core/src/wake/forbidden_fr.txt`): neighbours of
// « Sténo », then of « Scribe » (the former default, still a possible wake word).
const BANNED_VARIANTS: Record<string, string> = {
  stenographie: 'Mot courant en français (liste intégrée).',
  creneau: 'Mot courant en réunion de dev (liste intégrée).',
  scenario: 'Mot courant en réunion de dev (liste intégrée).',
  stylo: 'Mot courant en français (liste intégrée).',
  tenor: 'Mot courant en français (liste intégrée).',
  stereo: 'Mot courant en français (liste intégrée).',
  script:'Mot courant en réunion de dev (liste intégrée).',
  scripts: 'Mot courant en réunion de dev (liste intégrée).',
  description: 'Mot courant en réunion de dev (liste intégrée).',
  inscrit: 'Mot courant en français (liste intégrée).',
  inscrite: 'Mot courant en français (liste intégrée).',
  prescrire: 'Mot courant en français (liste intégrée).',
  transcrire: 'Mot courant en français (liste intégrée).',
  décrit: 'Mot courant en français (liste intégrée).',
};

export function createMockBackend(): Backend {
  const listeners = new Map<string, Set<(p: unknown) => void>>();
  const emit = <K extends EventName>(name: K, payload: EventMap[K]) => {
    listeners.get(name)?.forEach((cb) => {
      try {
        cb(clone(payload));
      } catch (e) {
        console.error(e);
      }
    });
  };

  let meetings: MeetingStore[] = seedMeetings();
  // --- Projets (fictifs) : ORION regroupe le daily, Brindille la revue d'architecture ---
  const PROJECT_DOC_LIMIT = 100_000;
  let nextProjectId = 3;
  let nextProjectFileId = 1;
  const seedDay = (days: number) => iso(new Date(Date.now() - days * 86_400_000));
  let projects: ProjectDetail[] = [
    {
      id: 1, name: 'ORION', template: 'daily', archived: false, created_at: seedDay(40), updated_at: seedDay(3),
      context: 'Plateforme de réservation ORION (service ms-booking). Mise en production prévue fin janvier ; surveiller le verrou de créneau et les erreurs 409.',
      files: [{ id: nextProjectFileId++, project_id: 1, name: 'cadrage-orion.md', kind: 'texte', size: 4200, chars: 4100, truncated: false, added_at: seedDay(40) }],
      doc_chars: 4100, doc_limit: PROJECT_DOC_LIMIT,
    },
    {
      id: 2, name: 'Brindille', template: 'client', archived: false, created_at: seedDay(20), updated_at: null,
      context: 'Client Brindille : export comptable mensuel. Livrables validés par la direction financière.',
      files: [], doc_chars: 0, doc_limit: PROJECT_DOC_LIMIT,
    },
  ];
  for (const m of meetings) {
    if (m.meeting.id === 'daily-orion') {
      m.meeting.project_id = 1;
      // An earlier decision of the project that this daily replaced (shown struck through).
      m.decisions.unshift({
        id: 900, meeting_id: m.meeting.id, text: 'Le batch de stations passe en pagination par 1 000.', created_at: seedDay(7),
        replaced_in: m.meeting.id, replaced_by: 'Le batch de stations (APP-1251) passe en pagination par 500, avec reprise sur erreur.',
      });
    }
    if (m.meeting.id === 'revue-archi-brindille') m.meeting.project_id = 2;
  }
  // Calendar series: the ORION daily is a recurring event; series linked to projects.
  const meetingSeries = new Map<string, { series: string; title: string }>([['daily-orion', { series: 'daily-orion-series', title: 'Daily ORION' }]]);
  const seriesLinks = new Map<string, { project: number; title: string }>();
  const findProject = (id: unknown) => {
    const p = projects.find((x) => x.id === Number(id));
    if (!p) throw 'Projet introuvable.';
    return p;
  };
  /** Like the core: every field of the contract, and no other one. */
  const strictSettings = (s: unknown) => {
    const exact = (v: unknown, keys: string[], optional: string[] = []) => {
      if (!v || typeof v !== 'object') throw 'argument « settings » invalide';
      const got = Object.keys(v);
      if (keys.some((k) => !got.includes(k)) || got.some((k) => !keys.includes(k) && !optional.includes(k))) throw 'argument « settings » invalide';
    };
    exact(s, ['repoIds', 'connectors', 'correlation', 'confidential', 'retentionDays'], ['agent']);
    if (typeof (s as { confidential: unknown }).confidential !== 'boolean') throw 'argument « settings » invalide';
    const agent = (s as { agent?: Record<string, Record<string, string>> | null }).agent;
    if (agent) {
      exact(agent, ['search', 'summary', 'quick']);
      for (const c of Object.values(agent)) {
        exact(c, ['agent', 'model', 'effort']);
        if (c.model.trim() && !/^[A-Za-z0-9][A-Za-z0-9._:/@[\]+-]{0,127}$/.test(c.model.trim())) throw `Modèle invalide : ${c.model}`;
      }
    }
  };
  /** Like the core: what was derived from a project's meetings goes when one of them does. */
  const forgetStatus = (id: number | null | undefined) => {
    const p = projects.find((x) => x.id === id);
    if (p) p.status = null;
  };
  /** A meeting that was readable and may have contributed is withdrawn from its project. */
  const withdrawn = (s: ReturnType<typeof find>) => {
    const empty = ![s.segments, s.reports, s.actions, s.decisions, s.notes, s.requests.filter((r) => r.status === 'done')].some((l) => l.length);
    if (!s.meeting.confidential && !empty) forgetStatus(s.meeting.project_id);
  };
  // Extracts (issue #947): pointers to sentences, read from the transcript as it is now. A deleted
  // or confidential meeting has none (the core deletes them; here they are dropped when read).
  type MockExtract = { id: number; meeting_id: string; segment_ids: number[]; t0: number | null; t1: number | null; title: string | null; created_at: string; updated_at: string };
  let extracts: MockExtract[] = [];
  let nextExtractId = 1;
  const extractTitle = (v: unknown) => {
    const t = String(v ?? '').split(/\s+/).filter(Boolean).join(' ');
    if ([...t].length > 500) throw 'Titre de l’extrait trop long (plus de 500 caractères).';
    return t || null;
  };
  const extractView = (x: MockExtract): Extract | null => {
    const s = meetings.find((m) => m.meeting.id === x.meeting_id);
    if (!s || s.meeting.confidential) return null;
    const sentences = s.segments
      .filter((seg) => x.segment_ids.includes(seg.id) && !seg.private && !seg.is_echo)
      .sort((p, q) => (p.t0 ?? 0) - (q.t0 ?? 0) || p.seq - q.seq)
      .map((seg) => ({
        segment_id: seg.id, ts: seg.ts, t0: seg.t0, t1: seg.t1, speaker: seg.speaker,
        display_name: s.speakers.find((p) => p.label === seg.speaker)?.display_name ?? null, text: seg.text,
      }));
    return {
      id: x.id, meeting_id: s.meeting.id, meeting_title: s.meeting.title, meeting_started_at: s.meeting.started_at,
      project_id: s.meeting.project_id ?? null, t0: x.t0, t1: x.t1, title: x.title, created_at: x.created_at, updated_at: x.updated_at, sentences,
    };
  };
  const findExtract = (id: unknown) => {
    const x = extracts.find((e) => e.id === Number(id));
    const view = x && extractView(x);
    if (!x || !view) throw 'Extrait introuvable.';
    return { x, view };
  };
  const dropExtracts = (meetingId: string) => {
    extracts = extracts.filter((e) => e.meeting_id !== meetingId);
  };
  const projectName = (name: unknown) => {
    const n = String(name ?? '').split(/\s+/).filter(Boolean).join(' ').slice(0, 120);
    if (!n) throw 'Le nom du projet est vide.';
    return n;
  };
  const projectSummary = (p: ProjectDetail): ProjectSummary => {
    const ms = meetings.filter((m) => m.meeting.project_id === p.id);
    const past = ms.filter((m) => m.meeting.status !== 'planned').map((m) => m.meeting.started_at).sort();
    const next = ms.filter((m) => m.meeting.status === 'planned').map((m) => m.meeting.started_at).sort();
    const { files: _f, doc_chars: _c, doc_limit: _l, status: _s, ...base } = p;
    return {
      ...clone(base), meeting_count: past.length, open_actions: ms.flatMap((m) => m.actions).filter((a) => a.status === 'open').length,
      last_meeting_at: past.at(-1) ?? null, next_meeting_at: next[0] ?? null,
    };
  };
  // Historique sans projet : deux points hebdo de la même série, suggérés comme projet.
  for (const [days, label] of [[13, '06/11'], [20, '30/10']] as const) {
    const start = new Date(Date.now() - days * 86_400_000);
    start.setHours(14, 0, 0, 0);
    meetings.push({
      meeting: {
        id: `point-hebdo-flotte-${days}`, title: `Point hebdo Flotte ${label} | Microsoft Teams`, title_source: 'calendar',
        started_at: iso(start), ended_at: iso(new Date(start.getTime() + 30 * 60_000)), status: 'done', confidential: false,
        agent_provider: 'claude-code', correlation: 'on_demand', call_app: 'teams', project_id: null,
      },
      segments: [], speakers: [{ label: 'Moi', display_name: null }], notes: [], requests: [], reports: [], refs: [], decisions: [], actions: [], drafts: [],
    });
  }
  const dismissedSuggestions = new Set<string>();
  const titleKey = (title: string) =>
    title.split('|')[0].normalize('NFD').replace(/\p{M}/gu, '').toLowerCase().replace(/[^\p{L}\p{N}]+/gu, ' ')
      .split(' ').filter((w) => w && !/\d/.test(w)).join(' ');
  const seriesName = (title: string) =>
    title.split('|')[0].split(/\s+/).filter((w) => w && !/\d/.test(w)).join(' ').replace(/[\s:,–—-]+$/, '').trim();
  const projectOfMeeting = (meetingId: string) => meetings.find((m) => m.meeting.id === meetingId)?.meeting.project_id ?? null;
  let historyRequests: Request[] = seedHistoryRequests();
  let settings: Settings = loadSettings();
  let connectors = seedConnectors();
  let repos = seedRepos();
  // As in the core, a removed repository's id is never given again.
  let nextRepoId = Math.max(0, ...repos.map((r) => r.id)) + 1;
  const agents = seedAgents();
  const audioDevices = seedAudioDevices();
  const unplugged = new Set<string>();
  let reqSeq = 100;
  let wakeTestCount = 0;
  const permissions: Record<PermissionKind, PermissionValue> = { microphone: 'granted', system_audio: 'unknown', accessibility: 'denied', calendar: 'granted' };

  const liveStore = () => meetings.find((m) => m.meeting.status === 'live');
  const find = (id: string) => {
    const m = meetings.find((x) => x.meeting.id === id);
    if (!m) throw 'Réunion introuvable.';
    return m;
  };

  // Bulk deletion, like the core: at most 1,000 ids, each one valid, repeats kept once; what
  // cannot be deleted is left out with the reason; one `steno://meetings` at the end.
  const bulkIds = <Id>(ids: unknown, valid: (id: unknown) => boolean): Id[] => {
    if (!Array.isArray(ids)) throw 'Argument « ids » invalide.';
    if (ids.length > 1000) throw 'Argument « ids » invalide : trop d’éléments dans ids (plus de 1000).';
    const bad = ids.find((id) => !valid(id));
    if (bad !== undefined) throw `Argument « ids » invalide : identifiant invalide dans ids : « ${String(bad)} ».`;
    return [...new Set(ids as Id[])];
  };
  const bulkMeetings = (ids: unknown, remove: boolean): BulkOutcome<string> => {
    const out: BulkOutcome<string> = { deleted: [], skipped: [] };
    for (const id of bulkIds<string>(ids, (x) => typeof x === 'string' && /^[A-Za-z0-9_-]{1,128}$/.test(x))) {
      const m = meetings.find((x) => x.meeting.id === id)?.meeting;
      if (!m) out.skipped.push({ id, title: null, reason: 'not_found' });
      else if (m.status === 'live' || m.status === 'planned') out.skipped.push({ id, title: m.title, reason: m.status });
      else out.deleted.push(id);
    }
    if (remove && out.deleted.length) {
      for (const id of out.deleted) {
        withdrawn(find(id));
        dropExtracts(id);
      }
      meetings = meetings.filter((m) => !out.deleted.includes(m.meeting.id));
      emit('steno://meetings', null);
      emitLive();
    }
    return out;
  };
  const bulkProjects = (ids: unknown, deleteMeetings: boolean, remove: boolean): BulkOutcome<number> => {
    const out: BulkOutcome<number> = { deleted: [], skipped: [], meetings: 0 };
    let count = 0;
    for (const id of bulkIds<number>(ids, (x) => Number.isInteger(x) && Number(x) > 0)) {
      const p = projects.find((x) => x.id === id);
      const ms = meetings.filter((m) => m.meeting.project_id === id);
      if (!p) out.skipped.push({ id, title: null, reason: 'not_found' });
      else if (deleteMeetings && ms.some((m) => m.meeting.status === 'live')) out.skipped.push({ id, title: p.name, reason: 'live' });
      else {
        out.deleted.push(id);
        count += ms.length;
      }
    }
    out.meetings = count;
    if (remove && out.deleted.length) {
      const gone = (m: { meeting: Meeting }) => out.deleted.includes(m.meeting.project_id ?? 0);
      if (deleteMeetings) meetings = meetings.filter((m) => !gone(m));
      else for (const m of meetings.filter(gone)) m.meeting.project_id = null;
      projects = projects.filter((p) => !out.deleted.includes(p.id));
      emit('steno://meetings', null);
      emitLive();
    }
    return out;
  };

  // L'écoute ne démarre jamais seule : un appel (Teams au départ) est simplement signalé.
  const live: LiveState = {
    state: 'idle',
    meeting: null,
    levels: { me: -90, them: -90 },
    aside: false,
    mic_muted: false,
    sidecar: 'running',
    last_error: null,
    pending_requests: 0,
    call: { active: true, app: 'teams', app_name: 'Microsoft Teams', title: TEAMS_TITLE },
    keep_audio: false,
  };
  const appName = (id: string) => settings.audio.call_apps.find((a) => a.id === id)?.name ?? id;
  // Kept meeting audio (D-004), as the core keeps it: never for a confidential meeting.
  const keptAudio = new Map<string, MeetingAudio>();
  const offAudio = (id: string): MeetingAudio => ({ meeting_id: id, state: 'off', bytes: 0, duration_s: 0, mime: null, cuts: [], error: null, no_audio: [] });
  // Sentences a merge added from a received file: never recorded here, so never played.
  const mergedSegments = new Set<number>();
  const asideCuts = (store: MeetingStore): [number, number][] => {
    const spans = store.segments.filter((x) => x.private && x.t0 != null).map((x) => [Math.max(0, x.t0! - 0.3), (x.t1 ?? x.t0!) + 0.3] as [number, number]);
    spans.sort((a, b) => a[0] - b[0]);
    const out: [number, number][] = [];
    for (const sp of spans) {
      const last = out.at(-1);
      if (last && sp[0] <= last[1]) last[1] = Math.max(last[1], sp[1]);
      else out.push(sp);
    }
    return out;
  };
  /** The audio kept of an ended meeting: about 25 kbit/s, asides cut. */
  const keepAudioOf = (store: MeetingStore) => {
    const cuts = asideCuts(store);
    const end = Math.max(60, ...store.segments.map((x) => x.t1 ?? x.t0 ?? 0)) + 2;
    const duration = end - cuts.reduce((n, c) => n + (c[1] - c[0]), 0);
    keptAudio.set(store.meeting.id, { meeting_id: store.meeting.id, state: 'kept', bytes: Math.round(duration * 3_200), duration_s: duration, mime: 'audio/wav', cuts, error: null, no_audio: [] });
  };
  const audioOf = (id: string): MeetingAudio => {
    const m = meetings.find((x) => x.meeting.id === id);
    if (!m || m.meeting.confidential) keptAudio.delete(id);
    const a = clone(keptAudio.get(id) ?? offAudio(id));
    if (a.state !== 'off') a.no_audio = (m?.segments ?? []).filter((x) => mergedSegments.has(x.id)).map((x) => x.id);
    return a;
  };
  {
    // One meeting of the demo keeps its audio.
    const demo = meetings.find((m) => m.meeting.status === 'done' && !m.meeting.confidential && m.segments.length > 3);
    if (demo) keepAudioOf(demo);
  }
  const emitLive = () => {
    live.pending_requests = allRequests().filter((r) => r.status === 'queued' || r.status === 'running').length;
    const m = liveStore();
    live.meeting = m ? clone(m.meeting) : live.state === 'processing' ? live.meeting : null;
    live.keep_audio = !!m && audioOf(m.meeting.id).state === 'on';
    emit('steno://live', live);
  };

  /** Comme le cœur : un appel d'une app désactivée n'est plus signalé. */
  const forgetDisabledCall = () => {
    if (live.call.active && !settings.audio.call_apps?.some((x) => x.id === live.call.app && x.enabled)) {
      live.call = { active: false, app: null, app_name: null, title: null };
      emitLive();
    }
  };

  function allRequests(): Request[] {
    return [...meetings.flatMap((m) => m.requests), ...historyRequests];
  }

  // --- Simulation de la réunion en direct ---
  let scriptPos = 0;
  let speaking = { me: false, them: false };
  const levelTimer = () => {
    if (live.state !== 'listening') {
      live.levels = { me: -90, them: -90 };
      return;
    }
    const target = (on: boolean) => (on ? -18 - Math.random() * 14 : -52 - Math.random() * 8);
    live.levels = {
      me: Math.round((live.levels.me * 0.35 + target(speaking.me || live.aside) * 0.65) * 10) / 10,
      them: Math.round((live.levels.them * 0.35 + target(speaking.them) * 0.65) * 10) / 10,
    };
    emit('steno://live', live);
  };
  setInterval(levelTimer, 250);

  /** Like the core (`add_live_note`): placed on the transcript and private during an aside when the meeting is being listened to. */
  function liveNote(store: MeetingStore, text: string, kind: Note['kind']): Note {
    const listening = store.meeting.status === 'live';
    const at = listening ? Math.round((Date.now() - new Date(store.meeting.started_at).getTime()) / 100) / 10 : null;
    const n: Note = { id: nextIds.note(), meeting_id: store.meeting.id, ts: iso(new Date()), text, source: 'user', at_s: at, kind, private: listening && live.aside };
    store.notes.push(n);
    emit('steno://notes', { meeting_id: store.meeting.id });
    return n;
  }

  function pushSegment(store: MeetingStore, speaker: string, text: string, priv = false): Segment {
    const start = new Date(store.meeting.started_at).getTime();
    const t0 = Math.round((Date.now() - start) / 100) / 10;
    const seg: Segment = {
      id: nextIds.seg(), meeting_id: store.meeting.id, seq: store.segments.length + 1, ts: iso(new Date()),
      t0, t1: t0 + Math.max(2, Math.round(text.length / 14)), channel: speaker === 'Moi' ? 'me' : 'them',
      speaker, text, private: priv, is_echo: false, request_id: null,
    };
    store.segments.push(seg);
    return seg;
  }

  const wakeDetect = (text: string): WakeDetect => detectWake(text, settings.voice);

  // --- IA locale (comme le cœur : `AgentSettings::local_only`, `local_model.rs`) ---
  const LOCAL_ONLY =
    "indisponible avec l'IA locale : elle ne rédige que les comptes rendus. Choisissez un agent IA dans Réglages → Agent pour poser des questions, corréler avec le code ou vérifier les actions";
  const tierAgent = (tier: 'quick' | 'search' | 'summary') => settings.agent.tiers[tier].agent.trim() || settings.agent.provider;
  const localOnly = () => tierAgent('quick') === 'local' || tierAgent('search') === 'local';
  const requireAgentFeatures = () => {
    if (localOnly()) throw LOCAL_ONLY;
  };
  const localModels = seedLocalModels();
  const installedModels = new Set<string>();
  let localDownload: LocalDownload | null = null;
  // Recording import: the one running or the last one, and its simulated progress.
  let recording: RecordingImport | null = null;
  let recordingTimer: ReturnType<typeof setInterval> | null = null;
  // Listening started: a running import is cancelled, as the core does (#954).
  function cancelImportForListening(): void {
    if (recording?.state !== 'running') return;
    if (recordingTimer) clearInterval(recordingTimer);
    recording.state = 'cancelled';
    recording.cancelled_by = 'listening';
    emit('steno://recording-import', clone(recording));
  }
  const RECORDING_EXTENSIONS = ['wav', 'wave', 'mp3', 'm4a', 'm4b', 'aac', 'mp4', 'm4v', 'mov', 'ogg', 'oga', 'opus', 'flac', 'aif', 'aiff', 'caf', 'webm', 'mkv'];
  /** A recording path checked as the core does (`inbound::recording`): absolute, a known extension. */
  const checkedRecording = (path: unknown): { path: string; name: string } => {
    const p = String(path ?? '').trim();
    if (!p.startsWith('/')) throw 'Chemin de l’enregistrement invalide.';
    const name = p.split('/').pop() ?? '';
    const ext = name.includes('.') ? name.split('.').pop()!.toLowerCase() : '';
    if (!RECORDING_EXTENSIONS.includes(ext)) throw 'Format de fichier non pris en charge.';
    return { path: p, name };
  };
  const recordingTitle = (name: string) => name.replace(/\.[^.]*$/, '').replace(/_/g, ' ').replace(/\s+/g, ' ').trim() || 'Enregistrement importé';
  /** The made-up sentences of an imported recording, two voices. */
  const RECORDING_SENTENCES: [number, number, string, string][] = [
    [1.2, 4.6, 'Eux-1', 'On commence par le planning du lot deux.'],
    [5.0, 9.4, 'Eux-2', 'La recette glisse d’une semaine, le banc de test arrive lundi.'],
    [10.1, 13.8, 'Eux-1', 'Alors on décale la démonstration au vendredi suivant.'],
    [14.5, 18.0, 'Eux-2', 'Je préviens l’équipe Hublot cet après-midi.'],
  ];
  let downloadTimer: ReturnType<typeof setInterval> | null = null;
  const localStatus = (): LocalModelStatus => ({
    active: localModels.some((m) => m.id === settings.agent.local_model) ? settings.agent.local_model : localModels[1].id,
    models: localModels.map((m) => ({ ...m, installed: installedModels.has(m.id) })),
    helper: true,
    machine: { ram_gb: 16, cores: 8, apple_silicon: true, cpu_supported: true },
    download: localDownload ? clone(localDownload) : null,
    catalog_overridden: false,
  });
  /** D-001: a confidential meeting gets a summary by the local AI only, when it is on and a model is ready. */
  const confidentialSummary = () => settings.privacy.confidential_local_summary && installedModels.has(localStatus().active);
  const syncLocalAgent = () => {
    const local = agents.find((a) => a.id === 'local');
    if (!local) return;
    const any = localModels.find((m) => installedModels.has(m.id));
    local.installed = !!any;
    local.version = any?.name ?? null;
    local.error = any ? null : 'modèle local non téléchargé : Réglages → Agent IA → Modèle local';
  };

  function createRequest(query: string, meetingId: string | null, origin: Request['origin'], intent?: Request['intent']): Request {
    const q = query.trim();
    let it: Request['intent'] = intent ?? 'search';
    if (!intent) {
      const f = fold(q);
      if (/^(note|retiens|ajoute)/.test(f)) it = 'note';
      else if (/^(verifie|confirme)/.test(f)) it = 'check';
      else if (/^(resume|recap)/.test(f)) it = 'recap';
    }
    const req: Request = {
      id: `req-${++reqSeq}`, meeting_id: meetingId, created_at: iso(new Date()), origin, intent: it, query: q,
      context_seconds: meetingId ? settings.agent.live_context_seconds : null,
      tier: it === 'note' || it === 'recap' ? 'quick' : 'search', status: 'queued', started_at: null,
      finished_at: null, error: null, summary: null, answer_md: null, tools_used: [],
    };
    const store = meetingId ? meetings.find((m) => m.meeting.id === meetingId) : undefined;
    if (store) store.requests.push(req);
    else historyRequests.push(req);

    // Politique lecture seule : toute demande de publication est refusée.
    if (/\b(poste|publie|envoie|partage)\b/i.test(q) && it !== 'note') {
      req.status = 'refused';
      req.error = 'Demande refusée : Sténo ne publie rien à l’extérieur (lecture seule).';
      req.finished_at = iso(new Date());
      setTimeout(() => { emit('steno://request', req); emitLive(); }, 50);
      return clone(req);
    }

    if (store?.meeting.confidential && it !== 'note') {
      req.status = 'refused';
      req.error = 'Réunion confidentielle : aucun appel à l’IA.';
      req.finished_at = iso(new Date());
      setTimeout(() => { emit('steno://request', req); emitLive(); }, 50);
      return clone(req);
    }

    setTimeout(() => { emit('steno://request', req); emitLive(); }, 50);
    setTimeout(() => {
      if (req.status !== 'queued') return;
      req.status = 'running';
      req.started_at = iso(new Date());
      emit('steno://request', req);
    }, 700);
    setTimeout(() => {
      if (req.status !== 'running') return;
      req.status = 'done';
      req.finished_at = iso(new Date());
      if (it === 'note') {
        req.answer_md = `Note ajoutée : **${q.replace(/^note\s*:?\s*/i, '')}**.`;
        req.summary = 'Note ajoutée.';
        if (store) liveNote(store, q.replace(/^note\s*:?\s*/i, ''), 'text').source = 'voice';
      } else if (it === 'history') {
        req.answer_md = `D'après vos réunions des 30 derniers jours :\n\n- **Daily ORION** (aujourd'hui) : pagination par 500 pour le batch de stations (APP-1251).\n- **Revue d'architecture** (hier) : export Brindille par fichier SFTP quotidien.\n\n_Recherche effectuée via le serveur MCP Sténo._`;
        req.summary = 'Deux réunions pertinentes trouvées.';
        req.tools_used = ['steno.search_meetings', 'steno.get_report'];
      } else if (/numéro de cadre/i.test(q)) {
        req.answer_md = `La validation est faite dans \`FrameNumberValidator.java:23\` par l'expression \`^[A-Z]{2}\\d{6}$\` : **aucune règle** pour les cadres importés ni les anciens modèles.\n\n- Les vélos cargo ont un préfixe à trois lettres et sont refusés.\n- Aucune table de référence des modèles dans le dépôt.\n\n**Sources**\n- [FrameNumberValidator.java:23](https://gitlab.example.com/orion/ms-fleet/-/blob/main/src/main/java/fr/orion/fleet/validation/FrameNumberValidator.java#L23)\n- [APP-1260 — Validation des numéros de cadre](https://jira.example.com/browse/APP-1260)`;
        req.summary = 'Regex ^[A-Z]{2}\\d{6}$ dans FrameNumberValidator.java:23, sans cadres importés ni vélos cargo.';
        req.tools_used = ['code.grep', 'code.read', 'jira.get_issue'];
      } else {
        req.answer_md = `Voici ce que j'ai trouvé pour « ${q} » :\n\n- Aucun résultat probant dans les dépôts cochés.\n- Deux tickets Jira proches : [APP-1251](https://jira.example.com/browse/APP-1251), [APP-1234](https://jira.example.com/browse/APP-1234).\n\n**Sources**\n- [Recherche Jira](https://jira.example.com/issues/?jql=text~%22${encodeURIComponent(q)}%22)`;
        req.summary = 'Deux tickets proches, rien dans le code.';
        req.tools_used = ['code.grep', 'jira.search'];
      }
      emit('steno://request', req);
      emitLive();
    }, it === 'note' ? 1400 : 6500);
    return clone(req);
  }

  /** Une phrase entendue pendant l'écoute : transcrite, puis éventuellement commande vocale. */
  function hear(store: MeetingStore, speaker: string, text: string) {
    speaking = { me: speaker === 'Moi', them: speaker !== 'Moi' };
    setTimeout(() => (speaking = { me: false, them: false }), 1600);
    const priv = live.aside && speaker === 'Moi';
    const seg = pushSegment(store, speaker, text, priv);
    const det = speaker === 'Moi' && !priv ? wakeDetect(text) : null;
    if (det?.detected && det.intent === 'stop') {
      // « Sténo, arrête l'écoute » : seule façon, avec le bouton et le raccourci, de terminer.
      const now = iso(new Date());
      const req: Request = {
        id: `req-${++reqSeq}`, meeting_id: store.meeting.id, created_at: now, origin: 'voice', intent: 'stop',
        query: text.replace(/^[^,]*,\s*/, '').replace(/[.!]+$/, ''), context_seconds: null, tier: 'quick',
        status: 'done', started_at: now, finished_at: now, error: null, summary: 'Écoute arrêtée.',
        answer_md: 'Écoute arrêtée à la voix. Le compte rendu est en préparation.', tools_used: [],
      };
      store.requests.push(req);
      seg.request_id = req.id;
      emit('steno://segment', seg);
      emit('steno://request', req);
      setTimeout(() => liveStore() === store && finishMeeting(store), 300);
      return;
    }
    if (det?.detected && det.query) {
      const req = createRequest(det.query, store.meeting.id, 'voice', det.intent as Request['intent']);
      seg.request_id = req.id;
    }
    emit('steno://segment', seg);
  }

  const segTimer = () => {
    const store = liveStore();
    if (!store || live.state !== 'listening') return;
    const [speaker, text] = LIVE_SCRIPT[scriptPos % LIVE_SCRIPT.length];
    scriptPos++;
    hear(store, speaker, text);
  };
  setInterval(segTimer, 2800);

  /** Rédactions en attente (délai laissé pour ajouter du contexte), comme la file du cœur. */
  const pendingReports = new Map<string, { at: number; timer: ReturnType<typeof setTimeout> }>();

  function writeReport(store: MeetingStore) {
    pendingReports.delete(store.meeting.id);
    store.meeting.status = 'done';
    store.reports.push({
      meeting_id: store.meeting.id, version: store.reports.length + 1, correlated: false,
      generated_at: iso(new Date()), provider: store.meeting.confidential ? 'local' : settings.agent.provider, model: null,
      markdown: `# ${store.meeting.title ?? 'Réunion'}\n\n## En bref\n- ${store.segments.length} interventions transcrites.\n- Estimation des tickets APP-1255 et APP-1260.\n\n## Décisions\n- APP-1260 estimé à 3 points, avec la table de référence des modèles de vélos.\n\n## Actions — qui / quoi / échéance\n| Qui | Quoi | Échéance |\n|---|---|---|\n| Moi | Analyser APP-1262 (doublons de comptes) | cette semaine |`,
    });
    store.decisions.push({ id: nextIds.decision(), meeting_id: store.meeting.id, text: 'APP-1260 estimé à 3 points, avec la table de référence des modèles de vélos.', created_at: iso(new Date()) });
    store.actions.push({ id: nextIds.action(), meeting_id: store.meeting.id, owner: 'Moi', text: 'Analyser APP-1262 (doublons de comptes)', due: null, status: 'open' });
    emit('steno://report', { meeting_id: store.meeting.id, version: store.reports.length });
    emit('steno://meetings', null);
  }

  function scheduleReport(store: MeetingStore, at: number) {
    const prev = pendingReports.get(store.meeting.id);
    if (prev) clearTimeout(prev.timer);
    const timer = setTimeout(() => writeReport(store), Math.max(0, at - Date.now()));
    pendingReports.set(store.meeting.id, { at, timer });
  }

  /** Summaries and correlations being written (`MeetingContext.in_progress`). */
  const runningJobs = new Map<string, Set<'report' | 'correlate'>>();
  function jobRuns(id: string, kind: 'report' | 'correlate', runs: boolean) {
    const set = runningJobs.get(id) ?? new Set();
    if (runs) set.add(kind);
    else set.delete(kind);
    runningJobs.set(id, set);
  }

  /** Comptes rendus en attente du quota de l'agent : nouvel essai automatique à `until`. */
  const quotaWaits = new Map<string, { agent: string; until: number; timer: ReturnType<typeof setTimeout> }>();

  function waitForQuota(store: MeetingStore, agent: string, minutes: number) {
    const id = store.meeting.id;
    const prev = pendingReports.get(id);
    if (prev) clearTimeout(prev.timer);
    pendingReports.delete(id);
    clearTimeout(quotaWaits.get(id)?.timer);
    const until = Date.now() + minutes * 60_000;
    const timer = setTimeout(() => retryAfterQuota(store, until), minutes * 60_000);
    quotaWaits.set(id, { agent, until, timer });
    store.meeting.status = 'processing';
    emit('steno://meetings', null);
  }

  /** Le quota est revenu (ou « Réessayer maintenant ») : la rédaction repart. */
  function retryAfterQuota(store: MeetingStore, at: number) {
    clearTimeout(quotaWaits.get(store.meeting.id)?.timer);
    quotaWaits.delete(store.meeting.id);
    scheduleReport(store, at);
  }

  /** Une modification du contexte repousse une rédaction en attente d'au moins 30 s. */
  function contextTouched(id: string) {
    const p = pendingReports.get(id);
    const store = meetings.find((x) => x.meeting.id === id);
    if (p && store && p.at < Date.now() + 30_000) scheduleReport(store, Date.now() + 30_000);
  }

  /** Meeting whose window after a stop waits to be shown (`take_stop_prompt`). */
  let stopPrompt: string | null = null;
  /** The only meeting that may be resumed: the last one stopped, until another starts. */
  let lastStopped: string | null = null;
  let draining: ReturnType<typeof setTimeout> | undefined;

  function resumableUntil(id: string): string | null {
    const s = meetings.find((x) => x.meeting.id === id);
    if (id !== lastStopped || !s?.meeting.ended_at || liveStore() || s.meeting.status === 'live') return null;
    const until = new Date(s.meeting.ended_at).getTime() + 15 * 60_000;
    return until > Date.now() ? new Date(until).toISOString() : null;
  }

  function finishMeeting(store: MeetingStore) {
    if (audioOf(store.meeting.id).state === 'on') keepAudioOf(store);
    store.meeting.status = 'processing';
    store.meeting.ended_at = iso(new Date());
    lastStopped = store.meeting.id;
    live.state = 'processing';
    live.meeting = clone(store.meeting);
    emitLive();
    emit('steno://meetings', null);
    const prompt = !!settings.report?.ask_context_on_stop && !store.meeting.confidential;
    const delay = settings.report?.context_delay_s ?? 0;
    if (store.meeting.confidential && !confidentialSummary()) store.meeting.status = 'ended';
    else if (!settings.report?.auto_summary) store.meeting.status = 'done';
    else if (store.meeting.confidential) scheduleReport(store, Date.now() + 3000);
    // An immediate summary waits for the window after the stop, ten minutes at most.
    else scheduleReport(store, Date.now() + (delay === 0 && prompt ? 600 : Math.max(3, delay)) * 1000);
    if (prompt) {
      stopPrompt = store.meeting.id;
      emit('steno://stop-prompt', null);
    }
    draining = setTimeout(() => {
      live.state = 'idle';
      live.meeting = null;
      live.aside = false;
      live.mic_muted = false;
      emitLive();
      emit('steno://meetings', null);
    }, 3000);
  }

  // --- Utilitaires de lecture ---
  function summary(s: MeetingStore, query?: string): MeetingSummary {
    const report = s.reports.at(-1);
    let snippet: string | null = null;
    if (query) {
      const fq = fold(query);
      const seg = s.segments.find((x) => !x.private && fold(x.text).includes(fq));
      if (seg) snippet = seg.text;
      else if (report) {
        const line = report.markdown.split('\n').find((l) => fold(l).includes(fq));
        snippet = line ? line.replace(/^[#\-|*\s]+/, '') : null;
      }
    } else if (report) {
      const m = report.markdown.split('## En bref')[1]?.split('\n').find((l) => l.startsWith('- '));
      snippet = m ? m.slice(2).replace(/[`*]/g, '') : null;
    } else if (s.segments.length) {
      snippet = s.segments.filter((x) => !x.private).at(-1)?.text ?? null;
    }
    return {
      ...clone(s.meeting),
      correlated: !!report?.correlated,
      open_actions: s.actions.filter((a) => a.status === 'open').length,
      segment_count: s.segments.length,
      snippet,
    };
  }

  function matches(s: MeetingStore, q: string): boolean {
    const fq = fold(q);
    return (
      fold(s.meeting.title ?? '').includes(fq) ||
      s.segments.some((x) => !x.private && fold(x.text).includes(fq)) ||
      fold(s.reports.at(-1)?.markdown ?? '').includes(fq)
    );
  }

  function actionWithMeeting(a: Action): Action {
    const s = meetings.find((m) => m.meeting.id === a.meeting_id);
    const named = s?.speakers.find((p) => p.label === a.owner)?.display_name;
    return { ...clone(a), meeting_title: s?.meeting.title ?? null, meeting_started_at: s?.meeting.started_at, ...(named ? { owner_display_name: named } : {}) };
  }

  function syllables(word: string): number {
    const groups = fold(word).replace(/e$/, '').match(/[aeiouy]+/g);
    return Math.max(1, groups?.length ?? 1);
  }

  function checkVariants(word: string, variants: string[]): VariantCheck {
    const res: VariantCheck = { accepted: [], rejected: [] };
    const vocab = settings.audio.vocabulary.map(fold);
    for (const raw of variants) {
      const v = raw.trim().toLowerCase();
      if (!v) continue;
      const f = fold(v);
      const banned = BANNED_VARIANTS[v] ?? BANNED_VARIANTS[f];
      if (banned) res.rejected.push({ variant: v, reason: banned });
      else if (vocab.includes(f)) res.rejected.push({ variant: v, reason: 'Fait partie du vocabulaire de l’équipe.' });
      else if (f.length < 3) res.rejected.push({ variant: v, reason: 'Trop court : déclencherait à tort.' });
      else if (!res.accepted.includes(v)) res.accepted.push(v);
    }
    void word;
    return res;
  }

  // --- Mini TOML (import/export des réglages) ---
  function toToml(s: Settings): string {
    const out: string[] = ['# Réglages Sténo — sans chemins ni données personnelles', ''];
    const val = (v: unknown): string =>
      Array.isArray(v) ? `[${v.map(val).join(', ')}]` : typeof v === 'string' ? JSON.stringify(v) : String(v);
    const isTableArray = (v: unknown) => Array.isArray(v) && v.length > 0 && v.every((x) => x !== null && typeof x === 'object');
    const walk = (obj: Record<string, unknown>, path: string, header = path ? `[${path}]` : '') => {
      const scalars = Object.entries(obj).filter(([, v]) => v === null || typeof v !== 'object' || (Array.isArray(v) && !isTableArray(v)));
      const tables = Object.entries(obj).filter(([, v]) => v !== null && typeof v === 'object' && !Array.isArray(v));
      const arrays = Object.entries(obj).filter(([, v]) => isTableArray(v));
      if (header) out.push(header);
      for (const [k, v] of scalars) if (v !== null) out.push(`${k} = ${val(v)}`);
      if (header) out.push('');
      for (const [k, v] of tables) walk(v as Record<string, unknown>, path ? `${path}.${k}` : k);
      for (const [k, v] of arrays) {
        const p = path ? `${path}.${k}` : k;
        for (const item of v as Record<string, unknown>[]) walk(item, p, `[[${p}]]`);
      }
    };
    const copy = clone(s) as unknown as Record<string, Record<string, unknown>>;
    delete copy.profile.name;
    delete copy.privacy.auto_export_dir;
    delete copy.privacy.auto_export_vault;
    delete copy.privacy.auto_export_wikilinks;
    walk(copy, '');
    return out.join('\n');
  }

  function fromToml(text: string): Settings {
    const next = clone(settings) as unknown as Record<string, unknown>;
    let table: Record<string, unknown> = next;
    const seenArrays = new Set<string>();
    for (const rawLine of text.split('\n')) {
      const line = rawLine.trim();
      if (!line || line.startsWith('#')) continue;
      const arr = line.match(/^\[\[([\w.]+)\]\]$/);
      if (arr) {
        const parts = arr[1].split('.');
        const last = parts.pop()!;
        table = next;
        for (const part of parts) {
          if (typeof table[part] !== 'object' || table[part] === null) table[part] = {};
          table = table[part] as Record<string, unknown>;
        }
        if (!seenArrays.has(arr[1])) {
          seenArrays.add(arr[1]);
          table[last] = [];
        }
        const item: Record<string, unknown> = {};
        (table[last] as Record<string, unknown>[]).push(item);
        table = item;
        continue;
      }
      const sec = line.match(/^\[([\w.]+)\]$/);
      if (sec) {
        table = next;
        for (const part of sec[1].split('.')) {
          if (typeof table[part] !== 'object' || table[part] === null) table[part] = {};
          table = table[part] as Record<string, unknown>;
        }
        continue;
      }
      const kv = line.match(/^([\w-]+)\s*=\s*(.+)$/);
      if (!kv) throw `Ligne invalide : ${line}`;
      try {
        table[kv[1]] = JSON.parse(kv[2]);
      } catch {
        throw `Valeur invalide pour « ${kv[1]} ».`;
      }
    }
    const out = next as unknown as Settings;
    // Like the core: the team's vocabulary is added to the user's, none is removed.
    const vocabulary = [...settings.audio.vocabulary];
    for (const w of out.audio.vocabulary ?? []) {
      const word = String(w).trim();
      if (word && !vocabulary.some((v) => v.trim().toLowerCase() === word.toLowerCase())) vocabulary.push(word);
    }
    out.audio.vocabulary = vocabulary;
    return out;
  }

  // --- Contexte des réunions ---
  const contexts = new Map<string, MeetingContext>();
  let nextFileId = 1;
  const ctxOf = (id: string): MeetingContext => {
    find(id);
    if (!contexts.has(id)) contexts.set(id, { meeting_id: id, text: '', template: null, files: [] });
    return contexts.get(id)!;
  };
  const templatesList = (): ReportTemplate[] => [
    ...MOCK_BUILTIN_TEMPLATES.map((t) => ({ ...t, instructions: '', builtin: true })),
    ...(settings.report?.templates ?? []).map((t) => ({ id: t.id, name: t.name, description: t.instructions.slice(0, 90), instructions: t.instructions, builtin: false })),
  ];
  const KINDS: Record<string, string> = { pdf: 'pdf', xlsx: 'tableur', xls: 'tableur', ods: 'tableur', csv: 'csv', docx: 'document', doc: 'document', rtf: 'document', md: 'texte', txt: 'texte', json: 'texte' };

  // --- Préparation des réunions : calendrier, réunions prévues, participants ---
  const participants = new Map<string, Participant[]>();
  const eventLinks = new Map<string, string>();
  const at = (days: number, h: number, m = 0) => {
    const d = new Date();
    d.setDate(d.getDate() + days);
    d.setHours(h, m, 0, 0);
    return d;
  };
  const calendarEvents = (): Omit<UpcomingEvent, 'meeting_id'>[] => [
    {
      id: 'evt-revue-nova', title: 'Revue Nova — v2', start: iso(at(1, 10)), end: iso(at(1, 11)), all_day: false,
      location: 'Teams', url: null, notes: 'Ordre du jour : périmètre de la v2, date de sortie, risques.', calendar: 'Travail',
      attendees: [
        { name: 'Inès Martin', email: 'ines.martin@exemple.fr', status: 'accepted', organizer: true, me: false },
        { name: null, email: 'paul.durand@exemple.fr', status: 'pending', organizer: false, me: false },
        { name: 'Camille', email: 'camille@exemple.fr', status: 'accepted', organizer: false, me: true },
      ],
    },
    {
      id: 'evt-point-client', title: 'Point client Brindille', start: iso(at(2, 14, 30)), end: iso(at(2, 15)), all_day: false,
      location: null, url: null, notes: null, calendar: 'Travail',
      attendees: [{ name: 'Sophie Bernard', email: 'sophie@brindille.example', status: 'accepted', organizer: false, me: false }],
    },
  ];
  /** Like the core: the planned meetings from 24 hours ago onward (older ones stay in `list_meetings`). */
  function planned(): Meeting[] {
    const since = Date.now() - 24 * 3_600_000;
    return meetings.filter((x) => x.meeting.status === 'planned' && Date.parse(x.meeting.started_at) >= since).map((x) => clone(x.meeting))
      .sort((a, b) => a.started_at.localeCompare(b.started_at));
  }
  function planMeeting(title: string, scheduledAt: string, eventId?: string): Meeting {
    if (eventId && eventLinks.has(eventId)) return clone(find(eventLinks.get(eventId)!).meeting);
    const ev = calendarEvents().find((e) => e.id === eventId);
    const start = new Date(scheduledAt);
    if (Number.isNaN(start.getTime())) throw 'Date prévue invalide.';
    const meeting: Meeting = {
      id: `prevue-${start.getTime()}`, title: title || ev?.title || 'Réunion prévue', title_source: ev ? 'calendar' : 'user',
      started_at: iso(start), ended_at: null, status: 'planned', confidential: false,
      agent_provider: settings.agent.provider, correlation: settings.correlation.mode, call_app: null,
    };
    meetings.unshift({ meeting, segments: [], speakers: [{ label: 'Moi', display_name: null }], notes: [], requests: [], reports: [], refs: [], decisions: [], actions: [], drafts: [] });
    if (ev) {
      eventLinks.set(ev.id, meeting.id);
      participants.set(meeting.id, ev.attendees.filter((x) => !x.me && x.status !== 'declined').map((x) => ({
        name: x.name ?? x.email!.split('@')[0].split('.').map((p) => p[0].toUpperCase() + p.slice(1)).join(' '), email: x.email, source: 'calendar',
      })));
      if (ev.notes) ctxOf(meeting.id).text = `Invitation du calendrier :\n${ev.notes}`;
    }
    emit('steno://meetings', null);
    return clone(meeting);
  }

  // --- Mises à jour (version 0.2.0 publiée) ---
  const updateStatus: UpdateStatus = {
    current: '0.1.0', latest: '0.2.0', available: true, url: 'https://github.com/NakileSolutions/Steno/releases/tag/v0.2.0',
    notes: '## Nouveautés\n- Contexte et documents dans le compte rendu\n- Formats de sortie personnalisés', published_at: iso(new Date()),
    checked_at: iso(new Date()), state: 'idle', message: null, source_dir: '/Users/camille/dev/steno', can_install: true, prebuilt_fallback: false, log_path: null,
  };
  const emitUpdate = () => emit('steno://update', clone(updateStatus));

  // --- `.steno` files (JSON in base64 here; the core writes a zip) ---
  type MockStenoFile = {
    format: 'steno-mock'; kind?: 'meeting'; share_id: string; sender: string | null; exported_at: string; transcript: boolean;
    meeting: Meeting; report: Report | null; decisions: string[];
    actions: Pick<Action, 'owner' | 'text' | 'due' | 'status' | 'check'>[]; segments: Segment[];
    /** The summary's https links (absent from files written before they were shared). */
    refs?: ReportRef[];
  };
  /** A project file: its template and its meetings, each one as a meeting file holds it. */
  type MockProjectFile = {
    format: 'steno-mock'; kind: 'project'; share_id: string; sender: string | null; exported_at: string; transcript: boolean;
    project: { name: string; context: string; template: string | null; language: string | null };
    meetings: MockStenoFile[];
  };
  const isHttps = (url: string | null | undefined) => !!url && /^https:\/\/[^\s@/?#]+/i.test(url.trim());
  const shareIds = new Map<string, string>(); // meeting id → share id
  const projectShareIds = new Map<number, string>(); // project id → share id
  const importedAt = new Map<string, string>(); // imported meeting id → exported_at of its file
  const imports = new Map<string, MeetingImport>();
  /** Files merged into a meeting: share id → that meeting, the newest file's date and sender. */
  const merges = new Map<string, { meeting_id: string; exported_at: string; from: string | null }>();
  /** What a file holds of a meeting that can be shared (as the core writes it). */
  function mockMeetingFile(s: MeetingStore, transcript: boolean, exportedAt: string): MockStenoFile {
    if (!shareIds.has(s.meeting.id)) shareIds.set(s.meeting.id, `share-${s.meeting.id}`);
    return {
      format: 'steno-mock', share_id: shareIds.get(s.meeting.id)!, sender: settings.profile.name.trim() || null,
      exported_at: exportedAt, transcript, meeting: clone(s.meeting),
      report: clone(s.reports.at(-1) ?? null), decisions: s.decisions.filter((d) => !d.replaced_in).map((d) => d.text),
      actions: s.actions.map((x) => ({
        owner: x.owner, text: x.text, due: x.due, status: x.status,
        check: x.check && { ...x.check, url: isHttps(x.check.url) ? x.check.url : null },
      })),
      refs: clone(s.refs.filter((r) => isHttps(r.url))),
      segments: transcript ? s.segments.filter((x) => !x.private && !x.is_echo).map((x) => ({ ...x, speaker: s.speakers.find((p) => p.label === x.speaker)?.display_name ?? x.speaker })) : [],
    };
  }
  /** The meetings of a project that go in its file, and those left out (as the core chooses them). */
  function projectFileMeetings(p: ProjectDetail): { kept: MeetingStore[]; leftOut: LeftOutMeeting[] } {
    if (p.confidential) throw 'Projet confidentiel : partage impossible.';
    const ms = meetings.filter((m) => m.meeting.project_id === p.id && m.meeting.status !== 'planned')
      .sort((x, y) => x.meeting.started_at.localeCompare(y.meeting.started_at));
    const leftOut = ms.filter((m) => m.meeting.confidential || m.meeting.status === 'live').map((m): LeftOutMeeting => ({
      meeting_id: m.meeting.id, title: m.meeting.title, started_at: m.meeting.started_at,
      reason: m.meeting.confidential ? 'confidential' : 'live',
    }));
    return { kept: ms.filter((m) => !m.meeting.confidential && m.meeting.status !== 'live'), leftOut };
  }
  /** Imports one meeting of a file (as the core does): an existing one is kept, or updated when asked and newer. */
  function importMockMeeting(file: MockStenoFile, projectId: number | null, confidential: boolean, update: boolean): ImportOutcome {
    const merged = mergedMeeting(file.share_id);
    if (merged) {
      if (!update || !(merged.exported_at < file.exported_at)) return { meeting_id: merged.meeting_id, status: 'existing' };
      mergeMockMeeting(file, find(merged.meeting_id));
      return { meeting_id: merged.meeting_id, status: 'updated' };
    }
    const local = localMeeting(file.share_id);
    if (local) {
      const newer = (importedAt.get(local) ?? file.exported_at) < file.exported_at;
      if (!update || !newer) return { meeting_id: local, status: 'existing' };
      const s = find(local);
      if (file.report) s.reports.push({ ...file.report, meeting_id: local, version: s.reports.length + 1, generated_at: iso(new Date()), correlated: false });
      s.refs = clone(file.refs ?? []);
      importedAt.set(local, file.exported_at);
      const previous = imports.get(local);
      if (previous) imports.set(local, { ...previous, from: file.sender, exported_at: file.exported_at });
      return { meeting_id: local, status: 'updated' };
    }
    const project = projectId ? findProject(projectId) : null;
    if (project?.archived) throw 'Ce projet est archivé.';
    const id = `import-${Date.now()}-${meetings.length}`;
    const meeting: Meeting = {
      ...file.meeting, id, title_source: 'user', status: 'done', project_id: project?.id ?? null,
      confidential: confidential || !!project?.confidential, agent_provider: null,
    };
    meetings.unshift({
      meeting, speakers: [], notes: [], requests: [], refs: clone(file.refs ?? []), drafts: [],
      segments: file.segments.map((x, i) => ({ ...x, id: nextIds.seg(), meeting_id: id, seq: i + 1, channel: 'them' as const, private: false, is_echo: false, request_id: null })),
      reports: file.report ? [{ ...file.report, meeting_id: id, version: 1, correlated: false }] : [],
      decisions: file.decisions.map((text) => ({ id: nextIds.decision(), meeting_id: id, text, created_at: iso(new Date()) })),
      actions: file.actions.map((x) => ({ ...x, id: nextIds.action(), meeting_id: id, status: x.status === 'done' ? ('done' as const) : ('open' as const) })),
    });
    shareIds.set(id, file.share_id);
    importedAt.set(id, file.exported_at);
    imports.set(id, { from: file.sender, imported_at: iso(new Date()), exported_at: file.exported_at });
    return { meeting_id: id, status: 'created' };
  }
  const utf8Base64 = (text: string) => {
    const bytes = new TextEncoder().encode(text);
    let bin = '';
    for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
    return btoa(bin);
  };
  const utf8Text = (data: string) => new TextDecoder().decode(Uint8Array.from(atob(data.trim()), (c) => c.charCodeAt(0)));
  function readStenoFile(data: string): MockStenoFile | MockProjectFile {
    try {
      const file = JSON.parse(utf8Text(data)) as MockStenoFile | MockProjectFile;
      if (file.format === 'steno-mock') return file;
    } catch {
      // Not base64 or not JSON: not a file of this fake backend.
    }
    throw 'Ce fichier n’est pas un fichier Sténo.';
  }
  // A file protected by a password: the fake backend keeps the inner file as is (base64) with the
  // SHA-256 of the password, and answers like the core (the code `password_required` without a
  // password, one message for a wrong password or a damaged file).
  type MockLockedFile = { format: 'steno-mock-locked'; check: string; file: string };
  const sha256 = async (text: string) =>
    [...new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text)))].map((b) => b.toString(16).padStart(2, '0')).join('');
  const checkPassword = (password: string) => {
    if ([...password].length < 8) throw 'Mot de passe trop court (au moins 8 caractères).';
    if ([...password].length > 1024) throw 'Mot de passe trop long (plus de 1024 caractères).';
  };
  async function lockStenoFile(data: string, password: string): Promise<string> {
    checkPassword(password);
    const locked: MockLockedFile = { format: 'steno-mock-locked', check: await sha256(password), file: data };
    return utf8Base64(JSON.stringify(locked));
  }
  /** The plain file `data` holds: `data` itself, or the protected file opened with `password`. */
  async function unlockStenoFile(data: string, password: unknown): Promise<string> {
    let locked: MockLockedFile | null = null;
    try {
      const json = JSON.parse(utf8Text(data)) as Partial<MockLockedFile>;
      if (json.format === 'steno-mock-locked') locked = json as MockLockedFile;
    } catch {
      // Not a protected file of this fake backend: read as a plain one.
    }
    if (!locked) return data;
    if (typeof password !== 'string') throw { message: 'Ce fichier Sténo est protégé par un mot de passe.', code: 'password_required' };
    checkPassword(password);
    if ((await sha256(password)) !== locked.check) throw 'Mot de passe incorrect ou fichier endommagé.';
    return locked.file;
  }
  /** Meeting (still there) that has this share id. */
  const localMeeting = (share: string) =>
    [...shareIds].find(([id, s]) => s === share && meetings.some((x) => x.meeting.id === id))?.[0];
  /** Meeting (still there) the file with this share id was merged into. */
  const mergedMeeting = (share: string) => {
    const m = merges.get(share);
    return m && meetings.some((x) => x.meeting.id === m.meeting_id) ? m : undefined;
  };
  /** Comparison key of a text (the core compares more finely: 4-grams, near sentences in time). */
  const textKey = (s: string) => s.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase().replace(/[^\p{L}\p{N}]+/gu, ' ').trim();
  /** Adds to the meeting `s` what the file has that it does not (as the core does, more simply). */
  function mergeMockMeeting(file: MockStenoFile, s: MeetingStore): MergeOutcome {
    const said = new Set(s.segments.map((x) => textKey(x.text)));
    let added = 0;
    for (const x of file.segments) {
      if (said.has(textKey(x.text))) continue;
      said.add(textKey(x.text));
      const id = nextIds.seg();
      mergedSegments.add(id);
      s.segments.push({ ...x, id, meeting_id: s.meeting.id, seq: s.segments.length + 1, channel: 'them', private: false, is_echo: false, request_id: null });
      added++;
    }
    s.segments.sort((x, y) => x.ts.localeCompare(y.ts));
    const decided = new Set(s.decisions.map((d) => textKey(d.text)));
    const decisions = file.decisions.filter((text) => !decided.has(textKey(text)));
    for (const text of decisions) s.decisions.push({ id: nextIds.decision(), meeting_id: s.meeting.id, text, created_at: iso(new Date()) });
    const todo = new Set(s.actions.map((x) => textKey(x.text)));
    const actions = file.actions.filter((x) => !todo.has(textKey(x.text)));
    for (const x of actions) s.actions.push({ ...x, id: nextIds.action(), meeting_id: s.meeting.id, status: x.status === 'done' ? 'done' : 'open' });
    const urls = new Set(s.refs.map((r) => r.url));
    const refs = (file.refs ?? []).filter((r) => !urls.has(r.url));
    s.refs.push(...clone(refs));
    const previous = merges.get(file.share_id);
    if (!previous || previous.exported_at < file.exported_at) merges.set(file.share_id, { meeting_id: s.meeting.id, exported_at: file.exported_at, from: file.sender });
    return {
      meeting_id: s.meeting.id, sentences_added: added, sentences_skipped_as_duplicates: file.segments.length - added,
      actions_added: actions.length, decisions_added: decisions.length, refs_added: refs.length,
      summary_queued: settings.report.auto_summary && added + actions.length + decisions.length > 0,
    };
  }
  /** A project's file, its meetings each as a meeting file holds them (as the core writes it). */
  function mockProjectFile(p: ProjectDetail, kept: MeetingStore[], transcript: boolean, exportedAt: string): MockProjectFile {
    if (!projectShareIds.has(p.id)) projectShareIds.set(p.id, `share-project-${p.id}`);
    return {
      format: 'steno-mock', kind: 'project', share_id: projectShareIds.get(p.id)!, sender: settings.profile.name.trim() || null,
      exported_at: exportedAt, transcript,
      project: { name: p.name, context: p.context, template: p.template, language: p.language ?? null },
      meetings: kept.map((s) => mockMeetingFile(s, transcript, exportedAt)),
    };
  }
  // --- Archives of `.steno` files (JSON in base64 here, its files as this fake backend writes them;
  // the core writes a zip of `.steno` files) ---
  type MockArchive = { format: 'steno-mock-archive'; files: { name: string; data: string }[] };
  /** What sharing these meetings or projects at once keeps and leaves out (as the core decides). */
  function mockSelection(a: Args): { share: SelectionShare; kept: MeetingStore[]; keptProjects: ProjectDetail[] } {
    const meetingIds = a.meetingIds as unknown[] | undefined;
    const projectIds = a.projectIds as unknown[] | undefined;
    if (!meetingIds === !projectIds) throw 'Précisez meetingIds ou projectIds, l’un des deux.';
    for (const [key, list] of [['meetingIds', meetingIds], ['projectIds', projectIds]] as const) {
      if (list && list.length > 500) throw `Argument « ${key} » invalide : trop d’éléments dans ${key} (plus de 500).`;
    }
    const share: SelectionShare = { files: 0, left_out: [], meetings_left_out: [] };
    const kept: MeetingStore[] = [];
    const keptProjects: ProjectDetail[] = [];
    for (const id of meetingIds ? [...new Set(meetingIds as string[])] : []) {
      const s = meetings.find((x) => x.meeting.id === id);
      const m = s?.meeting;
      const reason = !m ? 'not_found' : m.confidential ? 'confidential' : m.status === 'planned' ? 'planned' : m.status === 'live' ? 'live' : null;
      if (reason) share.left_out.push({ id, title: m?.title ?? null, reason });
      else kept.push(s!);
    }
    for (const id of projectIds ? [...new Set(projectIds as number[])] : []) {
      const p = projects.find((x) => x.id === Number(id));
      if (!p) share.left_out.push({ id, title: null, reason: 'not_found' });
      else if (p.confidential) share.left_out.push({ id, title: p.name, reason: 'confidential' });
      else {
        share.meetings_left_out.push(...projectFileMeetings(p).leftOut);
        keptProjects.push(p);
      }
    }
    share.files = kept.length + keptProjects.length;
    return { share, kept, keptProjects };
  }
  /** Name of a project's file, as the core names it: lowercase ASCII words joined by `-`. */
  const mockProjectFileName = (p: ProjectDetail) => {
    const slug = p.name.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '');
    return `${slug || `projet-${p.id}`}.steno`;
  };
  /** `name`, or `<stem>-2.<ext>`… when a file of the archive already has it (compared without case). */
  function uniqueName(name: string, taken: Set<string>): string {
    const dot = name.lastIndexOf('.');
    const [stem, ext] = dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ''];
    let candidate = name;
    for (let n = 2; taken.has(candidate.toLowerCase()); n++) candidate = `${stem}-${n}${ext}`;
    taken.add(candidate.toLowerCase());
    return candidate;
  }
  function readMockArchive(data: string): MockArchive {
    let json: { format?: string } | null = null;
    try {
      json = JSON.parse(utf8Text(data)) as { format?: string };
    } catch {
      // Not base64 or not JSON: not an archive of this fake backend.
    }
    if (json?.format === 'steno-mock-archive') return json as MockArchive;
    if (json?.format === 'steno-mock' || json?.format === 'steno-mock-locked') {
      throw 'Ce fichier est un fichier Sténo, pas une archive : renommez-le en .steno pour l’ouvrir.';
    }
    throw 'Ce fichier n’est pas une archive de fichiers Sténo.';
  }
  const isLocked = (data: string) => {
    try {
      return (JSON.parse(utf8Text(data)) as { format?: string }).format === 'steno-mock-locked';
    } catch {
      return false;
    }
  };
  const errorText = (e: unknown) => (typeof e === 'string' ? e : e instanceof Error ? e.message : String((e as { message?: unknown }).message ?? e));
  /** The meetings that took place while the file's meeting did, the longest overlap first (as the core chooses them). */
  function mockMergeCandidates(file: MockStenoFile): MergeCandidate[] {
    const span = (m: Meeting) => [Date.parse(m.started_at), Date.parse(m.ended_at ?? m.started_at)];
    const [from, to] = span(file.meeting);
    return meetings
      .filter((x) => x.meeting.status !== 'live' && x.meeting.status !== 'planned')
      .map((x) => {
        const [start, end] = span(x.meeting);
        return { x, overlap: Math.floor((Math.min(to, end) - Math.max(from, start)) / 1000) };
      })
      .filter((c) => c.overlap > 0)
      .sort((p, q) => q.overlap - p.overlap)
      .slice(0, 5)
      .map(({ x, overlap }) => ({
        meeting_id: x.meeting.id, title: x.meeting.title, started_at: x.meeting.started_at, ended_at: x.meeting.ended_at,
        overlap_seconds: overlap, confidential: x.meeting.confidential,
      }));
  }

  // --- Commandes ---
  type Args = Record<string, unknown>;
  const handlers: Record<string, (a: Args) => unknown> = {
    live_state: () => clone(live),
    start_meeting: (a) => {
      if (liveStore()) throw 'Une réunion est déjà en cours.';
      const start = new Date();
      // Réunion prévue dans la fenêtre ±30 min : reprise (comme le cœur).
      const due = meetings.find((x) => x.meeting.status === 'planned' && Math.abs(new Date(x.meeting.started_at).getTime() - start.getTime()) <= 30 * 60_000);
      if (due) {
        due.meeting.status = 'live';
        due.meeting.started_at = iso(start);
        due.meeting.call_app = a.inPerson ? 'room' : live.call.active ? live.call.app : null;
        if (a.projectId) due.meeting.project_id = findProject(a.projectId).id;
        scriptPos = 0;
        stopPrompt = null;
        lastStopped = null;
        clearTimeout(draining);
        live.state = 'listening';
        cancelImportForListening();
        emitLive();
        emit('steno://meetings', null);
        return clone(due.meeting);
      }
      const id = `reunion-${start.getTime()}`;
      const meeting: Meeting = {
        id, title: (a.title as string) || (!a.inPerson && live.call.active && live.call.title) || (a.inPerson ? 'Réunion en présentiel' : 'Réunion'),
        title_source: a.title ? 'user' : !a.inPerson && live.call.active && live.call.title ? 'call_window' : null,
        started_at: iso(start), ended_at: null, status: 'live', confidential: false,
        agent_provider: settings.agent.provider, correlation: settings.correlation.mode,
        call_app: a.inPerson ? 'room' : live.call.active ? live.call.app : null,
        project_id: a.projectId ? findProject(a.projectId).id : null,
      };
      meetings.unshift({ meeting, segments: [], speakers: [{ label: 'Moi', display_name: null }], notes: [], requests: [], reports: [], refs: [], decisions: [], actions: [], drafts: [] });
      if (settings.privacy.keep_meeting_audio && !meeting.confidential) keptAudio.set(id, { ...offAudio(id), state: 'on' });
      scriptPos = 0;
      stopPrompt = null;
      lastStopped = null;
      clearTimeout(draining);
      live.state = 'listening';
      cancelImportForListening();
      emitLive();
      emit('steno://meetings', null);
      return clone(meeting);
    },
    resume_stopped_meeting: (a) => {
      const id = String(a.id);
      const s = meetings.find((x) => x.meeting.id === id);
      if (!s || !resumableUntil(id)) throw 'Cette réunion ne peut plus être reprise.';
      const pending = pendingReports.get(id);
      if (pending) clearTimeout(pending.timer);
      pendingReports.delete(id);
      clearTimeout(draining);
      stopPrompt = null;
      lastStopped = null;
      s.meeting.status = 'live';
      s.meeting.ended_at = null;
      live.state = 'listening';
      cancelImportForListening();
      live.meeting = clone(s.meeting);
      emitLive();
      emit('steno://meetings', null);
      return clone(s.meeting);
    },
    take_stop_prompt: () => {
      const id = stopPrompt;
      stopPrompt = null;
      return id;
    },
    stop_meeting: () => {
      const s = liveStore();
      if (!s) throw 'Aucune réunion en cours.';
      finishMeeting(s);
      return null;
    },
    set_mic_muted: (a) => {
      live.mic_muted = !!a.on;
      emitLive();
      return null;
    },
    set_aside: (a) => {
      // Like the core: no effect outside a meeting.
      if (!liveStore()) return null;
      live.aside = !!a.on;
      emitLive();
      return null;
    },
    set_live_confidential: (a) => {
      const s = liveStore();
      if (!s) throw 'Aucune réunion en cours.';
      s.meeting.confidential = !!a.on;
      emitLive();
      emit('steno://meetings', null);
      return null;
    },
    ask: (a) => {
      // Notes, « annule » et « arrête l'écoute » restent possibles : seules les questions vont à l'agent.
      if (!/^(note|retiens|ajoute|annule|arrete)/.test(fold(String(a.query ?? '').trim()))) requireAgentFeatures();
      return createRequest(a.query as string, (a.meetingId as string) ?? null, 'text');
    },
    ask_history: (a) => {
      requireAgentFeatures();
      if (a.projectId && findProject(a.projectId).confidential) throw 'Projet confidentiel : aucun appel IA.';
      const r = createRequest(a.query as string, null, 'text', 'history');
      if (a.projectId) {
        const stored = historyRequests.find((x) => x.id === r.id);
        if (stored) stored.project_id = Number(a.projectId);
        r.project_id = Number(a.projectId);
      }
      return r;
    },
    cancel_request: (a) => {
      const r = allRequests().find((x) => x.id === a.id);
      if (r && (r.status === 'queued' || r.status === 'running')) {
        r.status = 'cancelled';
        r.finished_at = iso(new Date());
        emit('steno://request', r);
        emitLive();
      }
      return null;
    },
    recent_requests: (a) =>
      clone(allRequests().sort((x, y) => y.created_at.localeCompare(x.created_at)).slice(0, (a.limit as number) ?? 5)),
    list_meetings: (a) => {
      const f = (a.filter ?? {}) as MeetingFilter;
      let list = meetings.slice();
      if (f.query?.trim()) list = list.filter((s) => matches(s, f.query!.trim()));
      if (f.from) list = list.filter((s) => s.meeting.started_at.slice(0, 10) >= f.from!);
      if (f.to) list = list.filter((s) => s.meeting.started_at.slice(0, 10) <= f.to!);
      if (f.correlated !== undefined) list = list.filter((s) => !!s.reports.at(-1)?.correlated === f.correlated);
      if (f.openActions) list = list.filter((s) => s.actions.some((x) => x.status === 'open'));
      if (f.planned !== undefined) list = list.filter((s) => (s.meeting.status === 'planned') === f.planned);
      if (f.projectId) list = list.filter((s) => s.meeting.project_id === f.projectId);
      else if (f.noProject) list = list.filter((s) => !s.meeting.project_id);
      // Like the core: newest first, ties by id, so the pages asked with `offset` do not overlap.
      list.sort((x, y) => y.meeting.started_at.localeCompare(x.meeting.started_at) || y.meeting.id.localeCompare(x.meeting.id));
      const off = f.offset ?? 0;
      return list.slice(off, off + (f.limit ?? 200)).map((s) => summary(s, f.query?.trim()));
    },
    get_meeting: (a) => {
      const s = find(a.id as string);
      const detail: MeetingDetail = {
        meeting: s.meeting, speakers: s.speakers, notes: s.notes, requests: s.requests,
        report: s.reports.at(-1) ?? null,
        report_versions: s.reports.map((r) => ({ version: r.version, generated_at: r.generated_at, correlated: r.correlated })),
        refs: s.refs, decisions: s.decisions, actions: s.actions.map(actionWithMeeting), drafts: s.drafts,
        ...(imports.has(s.meeting.id) ? { import: imports.get(s.meeting.id) } : {}),
      };
      return clone(detail);
    },
    get_transcript: (a) => clone(find(a.id as string).segments.filter((x) => a.includePrivate || !x.private)),
    get_report_version: (a) => {
      const r = find(a.id as string).reports.find((x) => x.version === a.version);
      if (!r) throw 'Version introuvable.';
      return clone(r);
    },
    rename_meeting: (a) => {
      const s = find(a.id as string);
      s.meeting.title = String(a.title);
      s.meeting.title_source = 'user';
      emit('steno://meetings', null);
      emitLive();
      return null;
    },
    set_confidential: (a) => {
      const m = find(a.id as string).meeting;
      if (!a.on && m.project_id && findProject(m.project_id).confidential) throw 'Le projet de cette réunion est confidentiel.';
      if (a.on) withdrawn(find(a.id as string));
      if (a.on) dropExtracts(m.id);
      m.confidential = !!a.on;
      // D-001: ended without a summary, the local AI writes it.
      const store = find(a.id as string);
      if (a.on && settings.report.auto_summary && confidentialSummary() && !store.reports.length && (m.status === 'ended' || m.status === 'done')) scheduleReport(store, Date.now() + 1000);
      emit('steno://meetings', null);
      return null;
    },
    get_meeting_audio: (a) => audioOf(String(a.id)),
    set_keep_audio: (a) => {
      const id = String(a.id);
      const s = find(id);
      if (a.on) {
        if (s.meeting.confidential) throw 'L’audio d’une réunion confidentielle n’est jamais conservé.';
        const ended = s.meeting.status !== 'live' && s.meeting.status !== 'planned';
        if (ended && audioOf(id).state === 'off') throw 'L’enregistrement de cette réunion n’est plus disponible.';
        if (!ended && !keptAudio.has(id)) keptAudio.set(id, { ...offAudio(id), state: 'on' });
      } else keptAudio.delete(id);
      emitLive();
      emit('steno://meetings', null);
      return audioOf(id);
    },
    delete_meeting: (a) => {
      // Like the core: the meeting being listened to is never deleted (listening never stops on its own).
      if (find(a.id as string).meeting.status === 'live') throw 'Arrêtez l’écoute avant de supprimer cette réunion.';
      withdrawn(find(a.id as string));
      keptAudio.delete(String(a.id));
      dropExtracts(a.id as string);
      meetings = meetings.filter((m) => m.meeting.id !== a.id);
      emit('steno://meetings', null);
      emitLive();
      return null;
    },
    preview_delete_meetings: (a) => bulkMeetings(a.ids, false),
    delete_meetings: (a) => bulkMeetings(a.ids, true),
    rename_speaker: (a) => {
      const s = find(a.meetingId as string);
      const sp = s.speakers.find((x) => x.label === a.label);
      const name = String(a.displayName).trim() || null;
      if (sp) sp.display_name = name;
      else s.speakers.push({ label: String(a.label), display_name: name });
      return null;
    },
    add_note: (a) => {
      const s = find(a.meetingId as string);
      const text = String(a.text).trim();
      if (!text) throw 'La note est vide.';
      const n = liveNote(s, text, 'text');
      return clone(n);
    },
    mark_moment: (a) => {
      const s = a.meetingId ? find(a.meetingId as string) : liveStore();
      if (!s || s.meeting.status !== 'live') throw 'Aucune réunion en cours pour cette note.';
      return clone(liveNote(s, '', 'mark'));
    },
    update_note: (a) => {
      for (const s of meetings) {
        const n = s.notes.find((x) => x.id === a.id);
        if (n) n.text = String(a.text);
      }
      return null;
    },
    delete_note: (a) => {
      for (const s of meetings) {
        if (!s.notes.some((x) => x.id === a.id)) continue;
        s.notes = s.notes.filter((x) => x.id !== a.id);
        emit('steno://notes', { meeting_id: s.meeting.id });
      }
      return null;
    },
    list_extracts: (a) =>
      extracts
        .map(extractView)
        .filter((e): e is Extract => !!e && (!a.meetingId || e.meeting_id === a.meetingId) && (!a.projectId || e.project_id === Number(a.projectId)))
        .sort((p, q) => q.meeting_started_at.localeCompare(p.meeting_started_at) || (p.t0 ?? 0) - (q.t0 ?? 0) || p.id - q.id),
    create_extract: (a) => {
      const s = find(a.meetingId as string);
      if (s.meeting.confidential) throw 'Réunion confidentielle : pas d’extrait.';
      let title = extractTitle(a.title);
      let ids = Array.isArray(a.segmentIds) ? [...new Set((a.segmentIds as unknown[]).map(Number))] : [];
      if (a.noteId != null) {
        const n = s.notes.find((x) => x.id === Number(a.noteId));
        if (!n) throw 'Moment marqué introuvable.';
        if (n.kind !== 'mark' || n.private) throw 'Seul un moment marqué hors aparté peut devenir un extrait.';
        if (n.at_s == null) throw 'Ce moment marqué n’a pas d’heure dans la transcription.';
        const at = n.at_s;
        title ??= extractTitle(n.text);
        ids = s.segments.filter((x) => !x.private && !x.is_echo && (x.t1 ?? x.t0 ?? -1e9) >= at - 30 && (x.t0 ?? -1e9) <= at + 30).map((x) => x.id);
        if (!ids.length) throw 'Aucune phrase transcrite autour de ce moment.';
      }
      if (!ids.length) throw 'Choisissez au moins une phrase pour l’extrait.';
      const segs = ids.map((id) => s.segments.find((x) => x.id === id));
      if (segs.some((x) => !x)) throw 'Phrase introuvable dans cette réunion.';
      if (segs.some((x) => x!.private)) throw 'Une phrase dite en aparté ne va jamais dans un extrait.';
      if (segs.some((x) => x!.is_echo)) throw 'Un écho ne va pas dans un extrait.';
      const starts = segs.map((x) => x!.t0).filter((t): t is number => t != null);
      const ends = segs.map((x) => x!.t1 ?? x!.t0).filter((t): t is number => t != null);
      const now = iso(new Date());
      const x: MockExtract = {
        id: nextExtractId++, meeting_id: s.meeting.id, segment_ids: ids, t0: starts.length ? Math.min(...starts) : null,
        t1: ends.length ? Math.max(...ends) : null, title, created_at: now, updated_at: now,
      };
      extracts.push(x);
      emit('steno://meetings', null);
      return extractView(x)!;
    },
    rename_extract: (a) => {
      const { x } = findExtract(a.id);
      x.title = extractTitle(a.title);
      x.updated_at = iso(new Date());
      return extractView(x)!;
    },
    delete_extract: (a) => {
      findExtract(a.id);
      extracts = extracts.filter((e) => e.id !== Number(a.id));
      emit('steno://meetings', null);
      return null;
    },
    export_extract: (a) => {
      const { view } = findExtract(a.id);
      const en = settings.profile.language === 'en';
      const hm = (t: number | null) => {
        if (t == null) return '';
        const d = new Date(new Date(view.meeting_started_at).getTime() + t * 1000);
        return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
      };
      const day = new Date(view.meeting_started_at).toLocaleDateString(en ? 'en-GB' : 'fr-FR', { day: 'numeric', month: 'long', year: 'numeric' });
      const context = [view.meeting_title ?? (en ? 'Meeting' : 'Réunion'), day, view.t0 != null ? `${hm(view.t0)}–${hm(view.t1)}` : ''].filter(Boolean).join(', ');
      const clock = (t: number | null) => {
        const s = Math.floor(t ?? 0);
        return `${String(Math.floor(s / 60)).padStart(2, '0')}:${String(s % 60).padStart(2, '0')}`;
      };
      const lines = view.sentences.map((x) => `[${clock(x.t0)}] ${x.display_name ?? x.speaker}${en ? ': ' : ' : '}${x.text}`);
      if (a.format === 'markdown') return `## ${view.title ?? (en ? 'Extract' : 'Extrait')}\n\n_${context}_\n\n${lines.map((l) => `> ${l}  `).join('\n')}\n`;
      return `${view.title ? `${view.title}\n` : ''}${context}\n\n${lines.join('\n')}\n`;
    },
    save_extract: () => null,
    // The fake backend writes JSON instead of a zip, as for a meeting file: a meeting of its own
    // holding only the extract's sentences.
    export_extract_file: async (a) => {
      if (typeof a.password === 'string') checkPassword(a.password);
      const { view } = findExtract(a.id);
      const s = find(view.meeting_id);
      if (!view.sentences.length) throw 'Ce passage n’est plus dans la transcription.';
      const file = mockMeetingFile(s, true, new Date().toISOString());
      const ids = view.sentences.map((x) => x.segment_id);
      const data = utf8Base64(JSON.stringify({
        ...file, share_id: `share-extract-${view.id}`, report: null, decisions: [], actions: [], refs: [],
        meeting: { ...file.meeting, title: `${s.meeting.title ?? 'Réunion'} — ${view.title ?? 'extrait'}` },
        segments: file.segments.filter((x) => ids.includes(x.id)),
      }));
      return typeof a.password === 'string' ? lockStenoFile(data, a.password) : data;
    },
    save_extract_file: () => null,
    // As the core: refused without kept audio, for a confidential meeting, and when no sentence of the
    // extract has audio. The fake backend writes nothing: it answers the name the app would propose.
    save_extract_audio: (a) => {
      const { view } = findExtract(a.id);
      const s = find(view.meeting_id);
      if (s.meeting.confidential) throw 'Réunion confidentielle : pas d’audio d’extrait.';
      const audio = audioOf(view.meeting_id);
      if (audio.state !== 'kept') throw 'L’audio de cette réunion n’est pas conservé sur cet ordinateur.';
      if (!view.sentences.length) throw 'Ce passage n’est plus dans la transcription.';
      if (view.sentences.every((x) => audio.no_audio.includes(x.segment_id))) throw 'Aucune phrase de cet extrait n’a d’audio sur cet ordinateur.';
      return `${view.meeting_started_at.slice(0, 10)}-extrait-${view.id}.wav`;
    },
    regenerate_report: (a) => {
      const s = find(a.id as string);
      if (s.meeting.confidential && !confidentialSummary()) throw 'Réunion confidentielle : aucun compte rendu n’est généré.';
      if (quotaWaits.has(s.meeting.id)) {
        retryAfterQuota(s, Date.now() + 800);
        return null;
      }
      if (runningJobs.get(s.meeting.id)?.has('report')) throw 'Un compte rendu est déjà en cours de rédaction.';
      const prevStatus = s.meeting.status;
      s.meeting.status = 'processing';
      jobRuns(s.meeting.id, 'report', true);
      emit('steno://meetings', null);
      setTimeout(() => {
        jobRuns(s.meeting.id, 'report', false);
        const last = s.reports.at(-1);
        const md = last ? last.markdown.split('\n## Liens avec le code')[0] : `# ${s.meeting.title}\n\n## En bref\n- Compte rendu régénéré.`;
        s.reports.push({ meeting_id: s.meeting.id, markdown: md, generated_at: iso(new Date()), provider: s.meeting.confidential ? 'local' : settings.agent.provider, model: settings.agent.models.summary || null, correlated: false, version: s.reports.length + 1 });
        s.meeting.status = prevStatus === 'processing' ? 'done' : prevStatus === 'ended' ? 'done' : prevStatus;
        emit('steno://report', { meeting_id: s.meeting.id, version: s.reports.length });
        emit('steno://meetings', null);
      }, 2500);
      return null;
    },
    correlate: (a) => {
      requireAgentFeatures();
      const s = find(a.id as string);
      if (s.meeting.confidential) throw 'Réunion confidentielle : corrélation impossible.';
      if (s.meeting.correlation === 'off') throw 'Corrélation désactivée pour cette réunion.';
      const last = s.reports.at(-1);
      if (!last) throw 'Aucun compte rendu à corréler.';
      if (runningJobs.get(s.meeting.id)?.has('correlate')) throw 'Une corrélation est déjà en cours.';
      jobRuns(s.meeting.id, 'correlate', true);
      emit('steno://meetings', null);
      setTimeout(() => {
        jobRuns(s.meeting.id, 'correlate', false);
        const base = last.markdown.split('\n## Liens avec le code')[0];
        s.reports.push({ ...last, markdown: `${base}\n\n## Liens avec le code et les outils\n- Rien de contradictoire trouvé dans les dépôts cochés.\n- Tickets cités vérifiés dans Jira.`, generated_at: iso(new Date()), correlated: true, version: s.reports.length + 1 });
        emit('steno://report', { meeting_id: s.meeting.id, version: s.reports.length });
        emit('steno://meetings', null);
      }, 3000);
      return null;
    },
    export_meeting: (a) => {
      const s = find(a.id as string);
      const report = s.reports.at(-1)?.markdown ?? `# ${s.meeting.title ?? s.meeting.id}`;
      const segs = s.segments.filter((x) => !x.private && !x.is_echo);
      const who = (l: string) => s.speakers.find((p) => p.label === l)?.display_name ?? l;
      const st = (t: number, sep: string) => {
        const ms = Math.round(Math.max(0, t) * 1000);
        const p = (n: number, w = 2) => String(n).padStart(w, '0');
        return `${p(Math.floor(ms / 3600000))}:${p(Math.floor(ms / 60000) % 60)}:${p(Math.floor(ms / 1000) % 60)}${sep}${p(ms % 1000, 3)}`;
      };
      if (a.format === 'txt') return `${s.meeting.title ?? 'Réunion'}\n\n${segs.map((x) => `[${x.ts.slice(11, 19)}] ${who(x.speaker)} : ${x.text}`).join('\n')}\n`;
      if (a.format === 'srt') return segs.map((x, i) => `${i + 1}\n${st(x.t0 ?? 0, ',')} --> ${st(x.t1 ?? (x.t0 ?? 0) + 2, ',')}\n${who(x.speaker)} : ${x.text}\n`).join('\n');
      if (a.format === 'vtt') return `WEBVTT\n\n${segs.map((x) => `${st(x.t0 ?? 0, '.')} --> ${st(x.t1 ?? (x.t0 ?? 0) + 2, '.')}\n<v ${who(x.speaker)}>${x.text}\n`).join('\n')}`;
      const tr = segs.map((x) => `- **${who(x.speaker)}** (${x.ts.slice(11, 19)}) : ${x.text}`);
      return `${report}\n\n## Transcription\n\n${tr.join('\n')}\n`;
    },
    save_export: () => null,
    // `.steno` files: the fake backend writes JSON instead of a zip (only it reads them back).
    export_meeting_file: async (a) => {
      if (typeof a.password === 'string') checkPassword(a.password);
      const s = find(a.id as string);
      if (s.meeting.confidential) throw 'Réunion confidentielle : partage impossible.';
      if (s.meeting.status === 'planned') throw 'Cette réunion n’a pas encore eu lieu.';
      if (s.meeting.status === 'live') throw 'La réunion est encore en cours.';
      const data = utf8Base64(JSON.stringify(mockMeetingFile(s, !!a.transcript, new Date().toISOString())));
      return typeof a.password === 'string' ? lockStenoFile(data, a.password) : data;
    },
    // Either kind, as the core does.
    inspect_meeting_file: async (a) => {
      const file = readStenoFile(await unlockStenoFile(a.data as string, a.password));
      const existing = (m: MockStenoFile) => {
        const merged = mergedMeeting(m.share_id);
        if (merged) return { meeting_id: merged.meeting_id, newer: merged.exported_at < file.exported_at, from: merged.from, merged: true };
        const local = localMeeting(m.share_id);
        if (!local) return null;
        return { meeting_id: local, newer: (importedAt.get(local) ?? file.exported_at) < file.exported_at, from: imports.get(local)?.from ?? null, merged: false };
      };
      const meetingPreview = (m: MockStenoFile) => ({
        share_id: m.share_id, title: m.meeting.title ?? '', started_at: m.meeting.started_at, ended_at: m.meeting.ended_at,
        segments: m.segments.length, decisions: m.decisions.length, actions: m.actions.length, refs: m.refs?.length ?? 0,
        existing: existing(m),
      });
      if (file.kind === 'project') {
        const localId = [...projectShareIds].find(([id, s]) => s === file.share_id && projects.some((p) => p.id === id))?.[0];
        const local = localId ? findProject(localId) : null;
        const preview: SharePreview = {
          kind: 'project', sender: file.sender, exported_at: file.exported_at, transcript: file.transcript,
          meetings: file.meetings.map(meetingPreview), existing: null,
          project: { share_id: file.share_id, name: file.project.name, existing: local ? { project_id: local.id, name: local.name, archived: local.archived } : null },
        };
        return preview;
      }
      const known = existing(file);
      const preview: SharePreview = {
        kind: 'meeting', sender: file.sender, exported_at: file.exported_at, transcript: file.transcript,
        meetings: [meetingPreview(file)], existing: known, project: null, merge_candidates: known ? [] : mockMergeCandidates(file),
      };
      return preview;
    },
    import_meeting_file: async (a) => {
      const file = readStenoFile(await unlockStenoFile(a.data as string, a.password));
      if (file.kind === 'project') throw 'Ce fichier Sténo contient un projet, pas une réunion.';
      const out = importMockMeeting(file, a.projectId ? Number(a.projectId) : null, !!a.confidential, !!a.update);
      if (out.status !== 'existing') emit('steno://meetings', null);
      return out;
    },
    // Merged into one of the user's meetings (as the core does: what it does not have yet is added).
    merge_meeting_file: async (a) => {
      const file = readStenoFile(await unlockStenoFile(a.data as string, a.password));
      if (file.kind === 'project') throw 'Ce fichier Sténo contient un projet, pas une réunion.';
      const s = find(a.meetingId as string);
      if (s.meeting.status === 'live') throw 'La réunion est encore en cours.';
      if (s.meeting.status === 'planned') throw 'Cette réunion n’a pas encore eu lieu.';
      const own = localMeeting(file.share_id);
      if (own) throw own === s.meeting.id ? 'Ce fichier est déjà cette réunion.' : 'Ce fichier est déjà une autre réunion : ouvrez-la.';
      const merged = mergedMeeting(file.share_id);
      if (merged && merged.meeting_id !== s.meeting.id) throw 'Ce fichier a déjà été fusionné dans une autre réunion.';
      const out = mergeMockMeeting(file, s);
      emit('steno://meetings', null);
      return out;
    },
    // A project as a `.steno` file (the meetings each as a meeting file holds them).
    preview_project_file: (a) => {
      const { kept, leftOut } = projectFileMeetings(findProject(a.id));
      return { meetings: kept.length, left_out: leftOut } satisfies ProjectFilePreview;
    },
    export_project_file: async (a) => {
      if (typeof a.password === 'string') checkPassword(a.password);
      const p = findProject(a.id);
      const { kept, leftOut } = projectFileMeetings(p);
      const plain = utf8Base64(JSON.stringify(mockProjectFile(p, kept, !!a.transcript, new Date().toISOString())));
      const data = typeof a.password === 'string' ? await lockStenoFile(plain, a.password) : plain;
      return { data, left_out: leftOut } satisfies ProjectFileExport;
    },
    import_project_file: async (a) => {
      const file = readStenoFile(await unlockStenoFile(a.data as string, a.password));
      if (file.kind !== 'project') throw 'Ce fichier Sténo contient une réunion, pas un projet.';
      let project: ProjectDetail;
      if (a.projectId) {
        project = findProject(a.projectId);
        if (project.archived) throw 'Ce projet est archivé.';
      } else {
        // As `import_project`: the template's format only when this Sténo knows it.
        const tpl = file.project.template && templatesList().some((x) => x.id === file.project.template) ? file.project.template : null;
        project = handlers.create_project({ name: file.project.name }) as ProjectDetail;
        project = handlers.update_project({ id: project.id, name: file.project.name, context: file.project.context, template: tpl, language: file.project.language }) as ProjectDetail;
        if (a.confidential) {
          const secret = { repoIds: null, connectors: null, correlation: null, confidential: true, retentionDays: null };
          project = handlers.set_project_settings({ id: project.id, settings: secret }) as ProjectDetail;
        }
      }
      // The project takes the file's share id when neither has one: a later file goes to it by default.
      if (![...projectShareIds.values()].includes(file.share_id) && !projectShareIds.has(project.id)) projectShareIds.set(project.id, file.share_id);
      const outcomes = file.meetings.map((m) => importMockMeeting(m, project.id, !!a.confidential, !!a.update));
      emit('steno://meetings', null);
      return { project_id: project.id, project_created: !a.projectId, meetings: outcomes } satisfies ProjectImportOutcome;
    },
    save_project_file: () => null,
    // App only: the save window and the files the OS opens (the page downloads and picks files itself).
    save_meeting_file: () => null,
    take_opened_files: () => [],
    pick_recording: () => '/home/demo/Enregistrements/Atelier_Hublot.m4a',
    inspect_recording: (a) => {
      const { path, name } = checkedRecording(a.path);
      return { path, file_name: name, size: 18_400_000, title: recordingTitle(name), started_at: iso(new Date(Date.now() - 86_400_000)) } satisfies RecordingPreview;
    },
    import_recording: (a) => {
      const { path, name } = checkedRecording(a.path);
      if (live.meeting) throw 'Une réunion est en cours d’écoute : importez l’enregistrement une fois l’écoute arrêtée.';
      if (recording?.state === 'running') throw 'Un enregistrement est déjà en cours d’import.';
      const project = a.projectId ? findProject(Number(a.projectId)) : null;
      if (project?.archived) throw 'Ce projet est archivé.';
      const title = String(a.title ?? '').trim() || recordingTitle(name);
      const startedAt = String(a.startedAt ?? '').trim() || iso(new Date(Date.now() - 86_400_000));
      const confidential = !!a.confidential || !!project?.confidential;
      const total = 612.5;
      const r: RecordingImport = {
        id: `import-${Date.now()}`, file_name: name, title, state: 'running', stage: 'starting', done: 0, total: 0,
        sentences: 0, confidential, meeting_id: null, error: null, cancelled_by: null,
      };
      recording = r;
      // Simulated: decoding, transcription, voices, then the meeting; a file named « damaged » fails.
      const steps: [RecordingImport['stage'], number][] = [['decode', 0], ['decode', total], ['transcribe', 0], ['transcribe', total / 2], ['transcribe', total], ['diarize', 0], ['diarize', total], ['saving', total]];
      let step = 0;
      recordingTimer = setInterval(() => {
        if (recording !== r || r.state !== 'running') return;
        if (/damaged|endommag/i.test(path) && step === 1) {
          if (recordingTimer) clearInterval(recordingTimer);
          r.state = 'failed';
          r.error = 'Ce fichier est endommagé ou incomplet.';
        } else if (step < steps.length) {
          [r.stage, r.done] = steps[step];
          r.total = total;
          r.sentences = r.stage === 'decode' ? 0 : Math.round((RECORDING_SENTENCES.length * r.done) / total);
          step++;
        } else {
          if (recordingTimer) clearInterval(recordingTimer);
          const id = `${startedAt.slice(0, 10)}-rec-${Date.now()}`;
          const meeting: Meeting = {
            id, title, title_source: 'user', started_at: startedAt, ended_at: iso(new Date(new Date(startedAt).getTime() + total * 1000)),
            status: 'done', confidential, agent_provider: null, correlation: 'auto', call_app: null, project_id: project?.id ?? null,
          };
          const at = (t: number) => iso(new Date(new Date(startedAt).getTime() + t * 1000));
          meetings.unshift({
            meeting, speakers: [{ label: 'Eux-1', display_name: null }, { label: 'Eux-2', display_name: null }], notes: [], requests: [], refs: [], drafts: [],
            segments: RECORDING_SENTENCES.map(([t0, t1, speaker, text], i) => ({
              id: nextIds.seg(), meeting_id: id, seq: i + 1, ts: at(t0), t0, t1, channel: 'them' as const, speaker, text, private: false, is_echo: false, request_id: null,
            })),
            reports: [], decisions: [], actions: [],
          });
          const context = String(a.context ?? '').trim();
          if (context) ctxOf(id).text = context;
          r.state = 'done';
          r.meeting_id = id;
          r.sentences = RECORDING_SENTENCES.length;
          emit('steno://meetings', null);
        }
        emit('steno://recording-import', clone(r));
      }, 120);
      emit('steno://recording-import', clone(r));
      return clone(r);
    },
    cancel_recording_import: (a) => {
      if (recording && recording.id === a.id && recording.state === 'running') {
        if (recordingTimer) clearInterval(recordingTimer);
        recording.state = 'cancelled';
        emit('steno://recording-import', clone(recording));
      }
      return null;
    },
    recording_import: () => (recording ? clone(recording) : null),
    open_meeting_file: () => {
      throw 'Ouvrir un fichier par son chemin : seulement dans l’app.';
    },
    // Several meetings or projects shared at once: one file each, in one archive (as the core does).
    preview_share_selection: (a) => mockSelection(a).share,
    export_selection_archive: async (a) => {
      if (typeof a.password === 'string') checkPassword(a.password);
      const { share, kept, keptProjects } = mockSelection(a);
      if (!share.files) throw 'Aucun élément à partager.';
      const exportedAt = new Date().toISOString();
      const taken = new Set<string>();
      const files: MockArchive['files'] = [];
      const add = async (name: string, file: MockStenoFile | MockProjectFile) => {
        const plain = utf8Base64(JSON.stringify(file));
        files.push({ name: uniqueName(name, taken), data: typeof a.password === 'string' ? await lockStenoFile(plain, a.password) : plain });
      };
      for (const s of kept) await add(`${s.meeting.id}.steno`, mockMeetingFile(s, !!a.transcript, exportedAt));
      for (const p of keptProjects) await add(mockProjectFileName(p), mockProjectFile(p, projectFileMeetings(p).kept, !!a.transcript, exportedAt));
      const archive: MockArchive = { format: 'steno-mock-archive', files };
      const name = `steno-${a.meetingIds ? 'reunions' : 'projets'}-${exportedAt.slice(0, 10)}.zip`;
      return { ...share, data: utf8Base64(JSON.stringify(archive)), name } satisfies SelectionArchive;
    },
    // The save window: app only (the page downloads the archive).
    save_selection_archive: () => null,
    inspect_archive: async (a) => {
      const archive = readMockArchive(a.data as string);
      if (!archive.files.length) throw 'Aucun fichier Sténo dans cette archive.';
      if (archive.files.some((f) => isLocked(f.data)) && typeof a.password !== 'string') {
        throw { message: 'Ce fichier Sténo est protégé par un mot de passe.', code: 'password_required' };
      }
      // The password must open the first protected file; a later one it does not open is listed.
      let unlocked = false;
      const files: ArchiveFilePreview[] = [];
      for (const f of archive.files) {
        try {
          const preview = (await handlers.inspect_meeting_file({ data: f.data, password: a.password })) as SharePreview;
          files.push({ name: f.name, preview: { ...preview, merge_candidates: [] }, error: null });
          unlocked ||= isLocked(f.data);
        } catch (e) {
          if (isLocked(f.data) && !unlocked && errorText(e) === 'Mot de passe incorrect ou fichier endommagé.') throw e;
          files.push({ name: f.name, preview: null, error: errorText(e) });
        }
      }
      return { files } satisfies ArchivePreview;
    },
    import_archive: async (a) => {
      if (a.projectId && findProject(a.projectId).archived) throw 'Ce projet est archivé.';
      const preview = (await handlers.inspect_archive(a)) as ArchivePreview;
      const archive = readMockArchive(a.data as string);
      const files: ArchiveFileOutcome[] = [];
      for (const [i, f] of archive.files.entries()) {
        const error = preview.files[i].error;
        if (error) {
          files.push({ name: f.name, meeting: null, project: null, error });
          continue;
        }
        const file = readStenoFile(await unlockStenoFile(f.data, a.password));
        if (file.kind === 'project') {
          // Into the project already imported from it when it is not archived, otherwise a new one.
          const known = [...projectShareIds].find(([id, s]) => s === file.share_id && projects.some((p) => p.id === id && !p.archived))?.[0];
          const out = (await handlers.import_project_file({ data: f.data, password: a.password, projectId: known, confidential: a.confidential, update: a.update })) as ProjectImportOutcome;
          files.push({ name: f.name, meeting: null, project: out, error: null });
        } else {
          files.push({ name: f.name, meeting: importMockMeeting(file, a.projectId ? Number(a.projectId) : null, !!a.confidential, !!a.update), project: null, error: null });
        }
      }
      emit('steno://meetings', null);
      return { files } satisfies ArchiveImportOutcome;
    },
    print_window: () => null,
    open_main: () => null,
    set_unsaved_changes: () => null,
    pause_meeting: () => {
      if (live.state !== 'listening') throw 'Aucune écoute en cours.';
      live.state = 'paused';
      emitLive();
      return null;
    },
    resume_meeting: () => {
      if (live.state !== 'paused') throw 'L’écoute n’est pas en pause.';
      live.state = 'listening';
      emitLive();
      return null;
    },
    search: (a) => {
      const q = String(a.query ?? '').trim();
      if (!q) return [];
      const fq = fold(q);
      const hits: SearchHit[] = [];
      for (const s of meetings.filter((m) => !a.projectId || m.meeting.project_id === Number(a.projectId))) {
        for (const seg of s.segments) {
          if (!seg.private && !seg.is_echo && fold(seg.text).includes(fq))
            hits.push({ meeting_id: s.meeting.id, title: s.meeting.title, started_at: s.meeting.started_at, kind: 'segment', snippet: seg.text, ts: seg.ts, segment_id: seg.id });
        }
        for (const n of s.notes) {
          if (!n.private && fold(n.text).includes(fq))
            hits.push({ meeting_id: s.meeting.id, title: s.meeting.title, started_at: s.meeting.started_at, kind: 'note', snippet: n.text, ts: n.ts, segment_id: null });
        }
        const md = s.reports.at(-1)?.markdown;
        if (md) {
          for (const line of md.split('\n')) {
            if (fold(line).includes(fq) && !line.startsWith('# '))
              hits.push({ meeting_id: s.meeting.id, title: s.meeting.title, started_at: s.meeting.started_at, kind: 'report', snippet: line.replace(/^[#\-|*\s]+/, '').replace(/[`*]/g, '').replace(/\s*\|\s*/g, ' · ').replace(/ · $/, ''), ts: null, segment_id: null });
          }
        }
      }
      // The user's extracts, by title or comment (never sent to the agent).
      for (const e of extracts.map(extractView)) {
        if (!e?.title || !fold(e.title).includes(fq) || (a.projectId && e.project_id !== Number(a.projectId))) continue;
        const first = e.sentences[0];
        hits.push({ meeting_id: e.meeting_id, title: e.meeting_title, started_at: e.meeting_started_at, kind: 'extract', snippet: e.title, ts: first?.ts ?? null, segment_id: first?.segment_id ?? null, extract_id: e.id });
      }
      // Like the core: at most 100 sentences, then at most 100 notes, then at most 100 summary lines, then the extracts.
      const kind = (k: SearchHit['kind']) => hits.filter((h) => h.kind === k).slice(0, 100);
      return [...kind('segment'), ...kind('note'), ...kind('report'), ...kind('extract')];
    },
    list_actions: (a) => {
      const f = (a.filter ?? {}) as ActionFilter;
      return meetings
        .flatMap((s) => s.actions.map(actionWithMeeting))
        .filter((x) => (!f.status || x.status === f.status) && (!f.owner || x.owner === f.owner))
        .filter((x) => !f.projectId || projectOfMeeting(x.meeting_id) === f.projectId)
        .filter((x) => (!f.from || (x.meeting_started_at ?? '').slice(0, 10) >= f.from) && (!f.to || (x.meeting_started_at ?? '').slice(0, 10) <= f.to))
        .sort((x, y) => (y.meeting_started_at ?? '').localeCompare(x.meeting_started_at ?? ''));
    },
    set_action_status: (a) => {
      for (const s of meetings) {
        const x = s.actions.find((y) => y.id === a.id);
        if (x) x.status = a.status as Action['status'];
      }
      emit('steno://meetings', null);
      return null;
    },
    list_decisions: (a) =>
      clone(meetings.flatMap((s) => s.decisions.map((d) => ({ ...d, meeting_title: s.meeting.title }))).filter((d) => !a.since || d.created_at >= (a.since as string))
        .filter((d) => !a.projectId || projectOfMeeting(d.meeting_id) === Number(a.projectId))
        .sort((x, y) => y.created_at.localeCompare(x.created_at))),
    list_projects: (a) =>
      projects.filter((p) => a.includeArchived || !p.archived).map(projectSummary)
        .sort((x, y) => Number(x.archived) - Number(y.archived) || (y.last_meeting_at ?? y.created_at).localeCompare(x.last_meeting_at ?? x.created_at)),
    get_project: (a) => {
      const p = findProject(a.id);
      return clone({ ...p, series: [...seriesLinks].filter(([, l]) => l.project === p.id).map(([series, l]) => ({ series, title: l.title })) });
    },
    link_calendar_series: (a) => {
      const id = String(a.meetingId);
      const s = meetingSeries.get(id);
      if (!s) throw 'Cette réunion ne vient pas d’un événement récurrent du calendrier.';
      if (!a.link) {
        seriesLinks.delete(s.series);
        emit('steno://meetings', null);
        return 0;
      }
      const pid = projectOfMeeting(id);
      if (!pid) throw 'Choisissez d’abord le projet de la réunion.';
      seriesLinks.set(s.series, { project: pid, title: s.title });
      let n = 0;
      for (const [mid, ms] of meetingSeries) {
        const st = meetings.find((x) => x.meeting.id === mid);
        if (ms.series === s.series && st && !st.meeting.project_id) {
          st.meeting.project_id = pid;
          n++;
        }
      }
      emit('steno://meetings', null);
      return n;
    },
    unlink_calendar_series: (a) => {
      if (!seriesLinks.delete(String(a.series))) throw 'Série introuvable.';
      emit('steno://meetings', null);
      return null;
    },
    create_project: (a) => {
      const p: ProjectDetail = {
        id: nextProjectId++, name: projectName(a.name), context: '', template: null, archived: false, created_at: iso(new Date()), updated_at: null,
        files: [], doc_chars: 0, doc_limit: PROJECT_DOC_LIMIT,
      };
      projects.push(p);
      emit('steno://meetings', null);
      return clone(p);
    },
    update_project: (a) => {
      const p = findProject(a.id);
      const t = (a.template as string | null) || null;
      if (t && !templatesList().some((x) => x.id === t)) throw `Format de compte rendu inconnu : ${t}`;
      const lang = (a.language as string | null) || null;
      if (lang && !['fr', 'en', 'es', 'de', 'it', 'pt', 'nl'].includes(lang)) throw `Langue inconnue : ${lang}`;
      Object.assign(p, { name: projectName(a.name), context: a.context == null ? p.context : String(a.context).trim(), template: t, language: lang, updated_at: iso(new Date()) });
      emit('steno://meetings', null);
      return clone(p);
    },
    set_project_settings: (a) => {
      const p = findProject(a.id);
      strictSettings(a.settings);
      const s = a.settings as {
        repoIds?: number[] | null; connectors?: string[] | null; correlation?: string | null; confidential?: boolean; retentionDays?: number | null;
        agent?: { search: { agent: string; model: string; effort: string }; summary: { agent: string; model: string; effort: string }; quick: { agent: string; model: string; effort: string } } | null;
      };
      if (s.agent) for (const c of [s.agent.search, s.agent.summary, s.agent.quick]) {
        if (c.agent && !agents.some((x) => x.id === c.agent)) throw `Agent inconnu : ${c.agent}`;
      }
      const blank = (c?: { agent: string; model: string; effort: string }) => !c || (!c.agent && !c.model && !c.effort);
      if (s.correlation && !['off', 'on_demand', 'auto'].includes(s.correlation)) throw `Mode de corrélation inconnu : ${s.correlation}`;
      const global = settings.privacy.transcript_retention_days;
      if (s.retentionDays != null && (s.retentionDays <= 0 || (global && s.retentionDays > global)))
        throw `La conservation d’un projet ne peut pas dépasser celle des réglages (${global} jours).`;
      Object.assign(p, {
        repo_ids: s.repoIds ? s.repoIds.filter((id) => repos.some((r) => r.id === id)) : null,
        connectors: s.connectors ? s.connectors.filter((n) => connectors.some((c) => c.name === n)) : null,
        correlation: s.correlation ?? null, confidential: !!s.confidential, retention_days: s.retentionDays ?? null,
        agent: s.agent && !(blank(s.agent.search) && blank(s.agent.summary) && blank(s.agent.quick)) ? clone(s.agent) : null,
      });
      if (p.confidential) {
        for (const m of meetings) if (m.meeting.project_id === p.id) m.meeting.confidential = true;
        forgetStatus(p.id);
      }
      emit('steno://meetings', null);
      return clone(p);
    },
    export_project: (a) => {
      const p = findProject(a.id);
      const q = (v: string) => JSON.stringify(v);
      return [
        '# Modèle de projet Sténo (sans dépôts, connecteurs, documents ni réunions)',
        `name = ${q(p.name)}`, `context = ${q(p.context)}`,
        ...(p.template ? [`template = ${q(p.template)}`] : []), ...(p.language ? [`language = ${q(p.language)}`] : []),
        ...(p.correlation ? [`correlation = ${q(p.correlation)}`] : []), `confidential = ${!!p.confidential}`,
      ].join('\n') + '\n';
    },
    merge_projects: (a) => {
      const src = findProject(a.from);
      const dst = findProject(a.into);
      if (src.id === dst.id) throw 'Un projet ne peut pas être fusionné avec lui-même.';
      if (dst.archived) throw 'Ce projet est archivé.';
      if (src.confidential && !dst.confidential) throw 'Un projet confidentiel ne peut pas être fusionné dans un projet qui ne l’est pas.';
      const a1 = dst.context.trim();
      const b1 = src.context.trim();
      const merged = b1 && a1 !== b1 ? (a1 ? `${a1}\n\n${b1}` : b1) : dst.context;
      if ([...merged].length > 60_000) throw 'Le contexte fusionné dépasserait 60000 caractères.';
      const docChars = (x: ProjectDetail) => x.files.reduce((n, f) => n + f.chars, 0);
      if (src.files.length && docChars(src) + docChars(dst) > 100_000) throw 'Les documents fusionnés dépasseraient 100000 caractères.';
      for (const m of meetings) {
        if (m.meeting.project_id === src.id) {
          m.meeting.project_id = dst.id;
          if (dst.confidential) m.meeting.confidential = true;
        }
      }
      dst.context = merged;
      forgetStatus(dst.id);
      dst.files.push(...src.files.map((f) => ({ ...f, project_id: dst.id })));
      projects = projects.filter((x) => x.id !== src.id);
      emit('steno://meetings', null);
      return clone(dst);
    },
    export_project_markdown: (a) => {
      const p = findProject(a.id);
      const ms = meetings.filter((m) => m.meeting.project_id === p.id).sort((x, y) => x.meeting.started_at.localeCompare(y.meeting.started_at));
      const acts = ms.flatMap((m) => m.actions);
      const line = (x: Action) => `- ${x.owner ? `**${x.owner}** — ` : ''}${x.text}`;
      return [
        `# ${p.name}`, '', '_Exporté de Sténo_',
        ...(p.context ? ['', '## Contexte de base', '', p.context] : []),
        '', '## Actions en attente', '', ...acts.filter((x) => x.status === 'open').map(line),
        '', '## Décisions', '', ...ms.flatMap((m) => m.decisions).filter((d) => !d.replaced_in).map((d) => `- ${d.text}`),
        '', '## Comptes rendus',
        ...ms.filter((m) => m.reports.length).flatMap((m) => ['', `### ${m.meeting.title ?? 'Réunion sans titre'} — ${m.meeting.started_at.slice(0, 10)}`, '', m.reports.at(-1)!.markdown.replace(/^# .*\n/, '').replace(/^(#+) /gm, '##$1 ')]),
      ].join('\n') + '\n';
    },
    import_project: (a) => {
      const toml = String(a.toml ?? '');
      const get = (k: string) => toml.match(new RegExp(`^${k}\\s*=\\s*"((?:[^"\\\\]|\\\\.)*)"`, 'm'))?.[1];
      const name = get('name');
      if (!name) throw 'TOML invalide';
      const p = handlers.create_project({ name }) as ProjectDetail;
      const tpl = get('template');
      return handlers.update_project({ id: p.id, name, context: get('context') ?? '', template: tpl && templatesList().some((x) => x.id === tpl) ? tpl : null, language: get('language') ?? null });
    },
    check_project_actions: (a) => {
      requireAgentFeatures();
      const p = findProject(a.id);
      if (p.confidential) throw 'Vérification des actions impossible : projet confidentiel, aucun appel IA.';
      if (settings.correlation.mode === 'off' || p.correlation === 'off') throw 'Vérification des actions impossible : la corrélation est désactivée.';
      const open = meetings.filter((m) => m.meeting.project_id === p.id && !m.meeting.confidential).flatMap((m) => m.actions).filter((x) => x.status === 'open');
      if (!open.length) throw 'Aucune action en attente à vérifier.';
      if (p.check_job && p.check_job.state !== 'error') throw 'Une vérification des actions est déjà en cours.';
      p.check_job = { state: 'running', error: null, finished_at: null };
      setTimeout(() => {
        p.check_job = null;
        open.forEach((x, k) => {
          x.check = k === 0
            ? { status: 'done', evidence: 'Fusionné dans `src/export.rs:12` (commit a1b2c3d).', url: 'https://code.example.test/nova/commit/a1b2c3d', checked_at: new Date().toISOString() }
            : { status: k === 1 ? 'in_progress' : 'unknown', evidence: k === 1 ? 'Branche `export-csv` ouverte, pas encore fusionnée.' : 'Rien de vérifiable dans les sources.', url: null, checked_at: new Date().toISOString() };
        });
        emit('steno://meetings', null);
      }, 600);
      return null;
    },
    refresh_project_status: (a) => {
      requireAgentFeatures();
      const p = findProject(a.id);
      if (p.confidential) throw 'État du projet impossible : projet confidentiel, aucun appel IA.';
      const ms = meetings.filter((m) => m.meeting.project_id === p.id && !m.meeting.confidential && m.reports.length);
      if (!ms.length) throw 'Aucun compte rendu dans ce projet.';
      if (p.status_job && p.status_job.state !== 'error') throw 'L’état du projet est déjà en cours de mise à jour.';
      p.status_job = { state: 'running', error: null, finished_at: null };
      setTimeout(() => {
        p.status_job = null;
        p.status = {
          markdown: `## Où en est le projet\n- ${ms.length} réunion(s) suivie(s) ; dernière : ${ms[0].meeting.title ?? 'sans titre'}.\n\n## Points d’attention\n- Rien à signaler.\n\n## Prochaines étapes\n- Mise en production prévue mardi.\n`,
          updated_at: new Date().toISOString(),
          context_proposal: p.context.includes('mardi') ? null : `${p.context.trim()} Mise en production prévue mardi.`.trim(),
          stale: false,
        };
        emit('steno://meetings', null);
      }, 600);
      return null;
    },
    apply_context_proposal: (a) => {
      const p = findProject(a.id);
      if (!p.status?.context_proposal) throw 'Aucune proposition de contexte.';
      if (a.proposal != null && a.proposal !== p.status.context_proposal) throw 'La proposition de contexte a changé : relisez-la avant de l’accepter.';
      p.context = p.status.context_proposal;
      p.status.context_proposal = null;
      emit('steno://meetings', null);
      return clone(p);
    },
    dismiss_context_proposal: (a) => {
      const p = findProject(a.id);
      if (p.status) p.status.context_proposal = null;
      emit('steno://meetings', null);
      return null;
    },
    project_brief: (a) => {
      const p = findProject(a.id);
      // Instants, not strings: seeded dates carry the local offset, `Date.now()` is UTC.
      const before = a.meetingId ? Date.parse(find(a.meetingId as string).meeting.started_at) : Date.now();
      const ms = meetings.filter((s) => s.meeting.project_id === p.id && !s.meeting.confidential);
      const last = ms
        .filter((s) => !['planned', 'live'].includes(s.meeting.status) && s.meeting.id !== a.meetingId && Date.parse(s.meeting.started_at) < before)
        .sort((x, y) => Date.parse(y.meeting.started_at) - Date.parse(x.meeting.started_at))[0];
      const md = last?.reports.at(-1)?.markdown ?? '';
      const q = /## (?:Questions ouvertes|Open questions)\n([\s\S]*?)(?:\n## |$)/.exec(md)?.[1]?.trim() ?? '';
      return clone({
        last_meeting: last ? { id: last.meeting.id, title: last.meeting.title, started_at: last.meeting.started_at } : null,
        decisions: last ? last.decisions.filter((d) => !d.replaced_in) : [],
        questions: q,
        actions: ms.flatMap((s) => s.actions.map(actionWithMeeting)).filter((x) => x.status === 'open'),
      });
    },
    restore_decision: (a) => {
      const d = meetings.flatMap((m) => m.decisions).find((x) => x.id === a.id);
      if (!d) throw 'Décision introuvable.';
      d.replaced_in = null;
      d.replaced_by = null;
      emit('steno://meetings', null);
      return null;
    },
    dismiss_action_check: (a) => {
      const x = meetings.flatMap((m) => m.actions).find((y) => y.id === a.id);
      if (!x) throw 'Action introuvable.';
      delete x.check;
      emit('steno://meetings', null);
      return null;
    },
    set_project_archived: (a) => {
      findProject(a.id).archived = !!a.on;
      emit('steno://meetings', null);
      return null;
    },
    delete_project: (a) => {
      const p = findProject(a.id);
      const ms = meetings.filter((m) => m.meeting.project_id === p.id);
      if (a.deleteMeetings) {
        if (ms.some((m) => m.meeting.status === 'live')) throw 'Une réunion du projet est en cours.';
        meetings = meetings.filter((m) => m.meeting.project_id !== p.id);
      } else {
        for (const m of ms) m.meeting.project_id = null;
      }
      projects = projects.filter((x) => x.id !== p.id);
      emit('steno://meetings', null);
      emitLive();
      return null;
    },
    preview_delete_projects: (a) => bulkProjects(a.ids, !!a.deleteMeetings, false),
    delete_projects: (a) => bulkProjects(a.ids, !!a.deleteMeetings, true),
    add_project_file: (a) => {
      const p = findProject(a.id);
      const name = String(a.name);
      const kind = KINDS[name.split('.').pop()?.toLowerCase() ?? ''];
      if (!kind) throw `Format non pris en charge : « ${name} » (PDF, Excel, CSV, Word, Markdown ou texte)`;
      const size = Math.floor((String(a.data).length * 3) / 4);
      const f: ProjectFile = { id: nextProjectFileId++, project_id: p.id, name, kind, size, chars: Math.min(size, 60000), truncated: size > 60000, added_at: iso(new Date()) };
      p.files.push(f);
      p.doc_chars += f.chars;
      return clone(f);
    },
    delete_project_file: (a) => {
      for (const p of projects) {
        const f = p.files.find((x) => x.id === Number(a.fileId));
        if (f) {
          p.files = p.files.filter((x) => x !== f);
          p.doc_chars -= f.chars;
        }
      }
      return null;
    },
    list_project_reports: (a) => {
      const p = findProject(a.id);
      return meetings
        .filter((m) => m.meeting.project_id === p.id && !m.meeting.confidential && m.reports.length)
        .sort((x, y) => y.meeting.started_at.localeCompare(x.meeting.started_at))
        .map((m): ProjectReport => {
          const r = m.reports.at(-1)!;
          return { meeting_id: m.meeting.id, title: m.meeting.title, started_at: m.meeting.started_at, version: r.version, generated_at: r.generated_at, markdown: r.markdown };
        });
    },
    suggest_projects: () => {
      const groups = new Map<string, MeetingStore[]>();
      for (const m of meetings.slice().sort((x, y) => y.meeting.started_at.localeCompare(x.meeting.started_at))) {
        const { title, title_source, status, project_id } = m.meeting;
        if (project_id || !title || status === 'planned' || status === 'live' || !['user', 'calendar', 'call_window'].includes(title_source ?? '')) continue;
        const key = titleKey(title);
        if (!key || dismissedSuggestions.has(key)) continue;
        groups.set(key, [...(groups.get(key) ?? []), m]);
      }
      return [...groups.entries()].filter(([, ms]) => ms.length >= 2).map(([key, ms]): ProjectSuggestion => ({
        key, name: seriesName(ms[0].meeting.title!) || key,
        project_id: projects.find((p) => !p.archived && titleKey(p.name) === key)?.id ?? null,
        meetings: ms.map((m) => ({ id: m.meeting.id, title: m.meeting.title, started_at: m.meeting.started_at })),
      }));
    },
    set_meetings_project: (a) => {
      let n = 0;
      for (const id of (a.meetingIds as string[]) ?? []) {
        const m = find(id);
        const pid = a.projectId == null ? null : findProject(a.projectId).id;
        if (m.meeting.project_id !== pid) {
          handlers.set_meeting_project({ meetingId: id, projectId: pid });
          n++;
        }
      }
      return n;
    },
    suggest_project: (a) => {
      const m = a.meetingId ? find(String(a.meetingId)).meeting : null;
      if (m?.project_id) return null;
      const title = (a.title as string | undefined) ?? (m && m.title_source !== 'inferred' ? m.title : null);
      const key = title ? titleKey(title) : '';
      if (!key) return null;
      const hit = meetings
        .filter((x) => x.meeting.id !== m?.id && x.meeting.project_id && !findProject(x.meeting.project_id).archived && x.meeting.title)
        .sort((x, y) => y.meeting.started_at.localeCompare(x.meeting.started_at))
        .find((x) => titleKey(x.meeting.title!) === key);
      return hit?.meeting.project_id ?? null;
    },
    dismiss_project_suggestion: (a) => {
      dismissedSuggestions.add(titleKey(String(a.key)));
      return null;
    },
    set_meeting_project: (a) => {
      const m = find(String(a.meetingId));
      const pid = a.projectId == null ? null : findProject(a.projectId).id;
      if (pid && pid !== m.meeting.project_id && findProject(pid).archived) throw 'Ce projet est archivé.';
      if (pid !== m.meeting.project_id) withdrawn(m);
      m.meeting.project_id = pid;
      if (pid && findProject(pid).confidential) {
        m.meeting.confidential = true;
        dropExtracts(m.meeting.id);
      }
      contextTouched(m.meeting.id);
      emit('steno://meetings', null);
      emitLive();
      return null;
    },
    get_settings: () => clone(settings),
    save_settings: (a) => {
      settings = clone(a.settings as Settings);
      // Comme le cœur : formats perso nommés, identifiant unique dérivé du nom.
      if (settings.report) {
        const ids = new Set(MOCK_BUILTIN_TEMPLATES.map((t) => t.id));
        settings.report.templates = settings.report.templates
          .filter((t) => t.name.trim())
          .map((t) => {
            let id = t.id && !MOCK_BUILTIN_TEMPLATES.some((b) => b.id === t.id) ? t.id : `perso-${fold(t.name.trim()).replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '')}`;
            const base = id;
            for (let n = 2; ids.has(id); n++) id = `${base}-${n}`;
            ids.add(id);
            return { ...t, id, name: t.name.trim() };
          });
      }
      storeSettings(settings);
      forgetDisabledCall();
      emit('steno://settings', clone(settings));
      return clone(settings);
    },
    export_settings: () => toToml(settings),
    import_settings: (a) => {
      settings = fromToml(String(a.toml));
      storeSettings(settings);
      forgetDisabledCall();
      emit('steno://settings', clone(settings));
      return clone(settings);
    },
    detect_agents: () => clone(agents),
    list_audio_devices: () => ({
      inputs: audioDevices.inputs.filter((d) => !unplugged.has(d.id)),
      outputs: audioDevices.outputs.filter((d) => !unplugged.has(d.id)),
    }),
    list_models: async (a) => {
      await sleep(250);
      return seedModels(String(a.provider));
    },
    test_agent: async (a) => {
      await sleep(1200);
      const ag = agents.find((x) => x.id === a.provider);
      if (!ag?.installed) return { ok: false, message: `${ag?.name ?? a.provider} n'est pas installé.`, duration_ms: 40 };
      const effort = typeof a.effort === 'string' ? a.effort : '';
      if (effort && !ag.efforts.includes(effort)) return { ok: false, message: `${ag.name} n'accepte pas le niveau de réflexion « ${effort} ».`, duration_ms: 60 };
      const extra = [typeof a.model === 'string' && a.model ? `modèle ${a.model}` : '', effort ? `réflexion ${effortLabel(effort).toLowerCase()}` : ''].filter(Boolean).join(', ');
      return { ok: true, message: `${ag.name} ${ag.version ?? ''} a répondu « OK » en mode non interactif${extra ? ` (${extra})` : ''}. Écriture bloquée : vérifié.`.replace('  ', ' '), duration_ms: 1184 };
    },
    list_connectors: () => clone(connectors),
    refresh_connectors: async () => {
      await sleep(900);
      // Detected again after "Delete everything", none of them chosen.
      const found = connectors.length ? connectors : seedConnectors().map((c) => ({ ...c, use_live: false, use_correlation: false }));
      connectors = found.map((c) => ({ ...c, detected_at: iso(new Date()) }));
      return clone(connectors);
    },
    update_connector: (a) => {
      const c = connectors.find((x) => x.id === a.id);
      if (!c) throw 'Connecteur introuvable.';
      if (!c.write_blockable && (a.useLive || a.useCorrelation))
        throw 'Ce connecteur ne peut pas être activé : l’agent ne sait pas bloquer ses outils d’écriture.';
      c.use_live = !!a.useLive;
      c.use_correlation = !!a.useCorrelation;
      return clone(c);
    },
    list_repos: () => clone(repos),
    add_repo: (a) => {
      const path = String(a.path);
      // As in the core: a folder already listed answers its entry, renamed only by an explicit label.
      const listed = repos.find((r) => r.path === path);
      if (listed) {
        if (typeof a.label === 'string' && a.label.trim()) listed.label = a.label;
        return clone(listed);
      }
      const r: Repo = { id: nextRepoId++, label: (a.label as string) || path.split('/').filter(Boolean).at(-1) || path, path, use_live: true, use_correlation: true, exclude_globs: '' };
      repos.push(r);
      return clone(r);
    },
    update_repo: (a) => {
      const r = a.repo as Repo;
      repos = repos.map((x) => (x.id === r.id ? clone(r) : x));
      return clone(r);
    },
    remove_repo: (a) => {
      repos = repos.filter((x) => x.id !== a.id);
      // As in the core: the id leaves every project's allowlist (an empty one reads no repository).
      for (const p of projects) if (p.repo_ids) p.repo_ids = p.repo_ids.filter((id) => id !== a.id);
      return null;
    },
    pick_folder: async () => {
      await sleep(300);
      const n = ['ms-stations', 'front-portail', 'lib-commons', 'ms-notify'];
      return `/Users/camille/dev/orion/${n[repos.length % n.length]}`;
    },
    check_wake_word: (a) => {
      const word = String(a.word ?? '').trim();
      const res: WakeCheck = { warnings: [], errors: [], syllables: syllables(word), history_count: 0, meetings_scanned: Math.min(20, meetings.length) };
      if (!word) {
        res.errors.push('Le mot d’appel ne peut pas être vide.');
        return res;
      }
      if (/\s/.test(word) && word.split(/\s+/).length > 2) res.errors.push('Deux mots au maximum.');
      if (res.syllables < 2 && !a.strict) res.warnings.push('Moins de 2 syllabes : risque de faux déclenchements. Le mode strict réduit ce risque.');
      const common = ['bonjour', 'merci', 'alors', 'donc', 'ticket', 'service', 'point'];
      if (common.includes(fold(word))) res.warnings.push('Mot très courant en français : risque élevé de faux déclenchements.');
      const fw = fold(word);
      res.history_count = meetings.reduce((n, s) => n + s.segments.filter((x) => !x.request_id && fold(x.text).includes(fw)).length, 0);
      if (res.history_count > 0)
        res.warnings.push(`Ce mot apparaît ${res.history_count} fois dans vos ${res.meetings_scanned} dernières réunions sans être une commande.`);
      const names = meetings.flatMap((s) => s.speakers.map((x) => x.display_name).filter(Boolean)) as string[];
      if (names.some((n) => fold(n) === fw)) res.warnings.push('C’est le prénom d’un collègue repéré dans vos transcriptions.');
      return res;
    },
    generate_variants: (a) => {
      const w = fold(String(a.word ?? '').trim());
      if (!w) return { accepted: [], rejected: [] };
      const cands = new Set<string>([w, w.replace(/e$/, ''), w.replace(/c/g, 'k'), w + 's', w.replace(/i/g, 'y')]);
      if (w === 'steno') ['stenos', 'esteno', 'stenau', 'stenot', 'creneau', 'scenario', 'stylo'].forEach((x) => cands.add(x));
      return checkVariants(w, [...cands]);
    },
    check_variants: (a) => checkVariants(String(a.word), (a.variants as string[]) ?? []),
    wake_detect: (a) => wakeDetect(String(a.text ?? '')),
    wake_test_record: async (a) => {
      const secs = Number(a.seconds) || 5;
      await sleep(Math.min(secs, 20) * 120 + 600);
      const w = settings.voice.wake_word;
      if (secs >= 10) {
        return { text: 'Le sténographe a noté le scénario du créneau de jeudi. Stéphane a prêté son stylo au ténor de la chorale. Il faudra rester sur le même tempo et étendre le délai. Tout est noté sur le tableau.' };
      }
      wakeTestCount++;
      const miss = wakeTestCount % 5 === 3;
      return { text: miss ? 'Scénario, cherche quelque chose.' : `${w}, cherche quelque chose.` };
    },
    doctor: async () => {
      await sleep(700);
      const system: DoctorItem[] = isLinux
        ? [
            { name: 'Système', status: 'ok', message: 'Ubuntu 24.04.1 LTS', fix: null },
            { name: 'Serveur son', status: 'ok', message: 'PulseAudio (on PipeWire 1.0.5)', fix: null },
            {
              name: 'Session',
              status: 'warn',
              message: 'Wayland : les raccourcis globaux de Sténo sont indisponibles',
              fix: 'Paramètres → Clavier → Raccourcis personnalisés : « /usr/bin/steno-app --toggle » (démarrer/arrêter l’écoute), « /usr/bin/steno-app --aside » (aparté), « /usr/bin/steno-app --note » (note rapide).',
            },
          ]
        : isWindows
        ? [
            { name: 'Windows', status: 'ok', message: 'Windows 11 (build 26100)', fix: null },
            { name: 'Micro', status: 'ok', message: 'autorisé', fix: null },
            { name: 'Audio du système', status: 'ok', message: 'autorisé', fix: null },
          ]
        : [
            { name: 'Microphone', status: 'ok', message: 'Autorisé.', fix: null },
            { name: 'Audio du système', status: 'warn', message: 'Pas encore demandé.', fix: 'Démarrez une réunion : macOS affichera la demande « Enregistrement audio du système ».' },
            { name: 'Accessibilité', status: 'error', message: 'Refusée : le titre des appels (Teams, Slack, Zoom…) ne sera pas lu.', fix: 'Réglages Système → Confidentialité et sécurité → Accessibilité → cochez Sténo.' },
          ];
      const items: DoctorItem[] = [
        ...system,
        { name: 'Apps de visio', status: 'ok', message: `Surveillées : ${settings.audio.call_apps.filter((x) => x.enabled).map((x) => x.name).join(', ') || 'aucune'}.`, fix: null },
        { name: 'Sidecar audio', status: 'ok', message: 'steno-audio 0.1.0, modèle de transcription présent.', fix: null },
        { name: 'Agent IA', status: 'ok', message: `${agents.find((x) => x.id === settings.agent.provider)?.name ?? settings.agent.provider} détecté.`, fix: null },
        { name: 'Politique lecture seule', status: 'ok', message: 'Test « poste sur Slack » : refusé comme attendu.', fix: null },
      ];
      return items;
    },
    get_permissions: () => {
      // Windows: the sidecar reports the microphone's privacy setting; an app's sound and window
      // titles need no permission, and there is no calendar source yet.
      if (isWindows) return { ...permissions, system_audio: 'granted', accessibility: 'granted', calendar: 'unknown', available: true, platform: 'windows' };
      if (!isLinux) return { ...permissions, available: true, platform: 'macos' };
      // `?session=x11`: an X11 session where the app registered its global shortcuts.
      const x11 = typeof location !== 'undefined' && new URLSearchParams(location.search).get('session') === 'x11';
      return {
        ...permissions,
        microphone: 'granted',
        system_audio: 'granted',
        available: true,
        platform: 'linux',
        sound_server: 'PulseAudio (on PipeWire 1.0.5)',
        session: x11 ? 'x11' : 'wayland',
        global_shortcuts: x11,
        app_command: '/usr/bin/steno-app',
      };
    },
    request_permission: (a) => {
      const k = String(a.kind) as PermissionKind;
      if (!(k in permissions)) throw `Permission inconnue : ${k}`;
      if (permissions[k] === 'unknown') setTimeout(() => (permissions[k] = 'granted'), 600);
      return null;
    },
    open_permission_settings: (a) => {
      const k = String(a.kind) as PermissionKind;
      if (!(k in permissions)) throw `Permission inconnue : ${k}`;
      // Simule l'utilisateur qui coche Sténo dans les Réglages Système.
      setTimeout(() => (permissions[k] = 'granted'), 1200);
      return null;
    },
    complete_onboarding: () => null,
    get_update_status: () => clone(updateStatus),
    agent_capabilities: () => ({ local_only: localOnly(), agent_features: !localOnly(), local_summary: tierAgent('summary') === 'local', confidential_summary: confidentialSummary() }),
    local_model_status: () => localStatus(),
    download_local_model: (a) => {
      const m = localModels.find((x) => x.id === a.id);
      if (!m) throw `modèle local inconnu : ${String(a.id)}`;
      if (installedModels.has(m.id)) return localStatus();
      if (localDownload && (localDownload.state === 'downloading' || localDownload.state === 'verifying'))
        throw 'un autre modèle local est en cours de téléchargement';
      localDownload = { model: m.id, received: 0, total: m.size, state: 'downloading', error: null };
      // Téléchargement simulé : dix étapes, puis vérification de la somme de contrôle.
      downloadTimer = setInterval(() => {
        if (!localDownload) return;
        localDownload.received = Math.min(localDownload.total, localDownload.received + Math.ceil(localDownload.total / 10));
        if (localDownload.received >= localDownload.total) {
          if (downloadTimer) clearInterval(downloadTimer);
          localDownload.state = 'done';
          installedModels.add(localDownload.model);
          syncLocalAgent();
        }
        emit('steno://local-model', clone(localDownload));
      }, 150);
      return localStatus();
    },
    delete_local_model: (a) => {
      const m = localModels.find((x) => x.id === a.id);
      if (!m) throw `modèle local inconnu : ${String(a.id)}`;
      if (localDownload?.model === m.id && localDownload.state === 'downloading') {
        if (downloadTimer) clearInterval(downloadTimer);
        localDownload = { ...localDownload, received: 0, state: 'cancelled' };
        emit('steno://local-model', clone(localDownload));
      }
      installedModels.delete(m.id);
      syncLocalAgent();
      return localStatus();
    },
    upcoming: () => ({
      planned: planned(),
      events: permissions.calendar === 'granted' ? calendarEvents().map((e) => ({ ...e, meeting_id: eventLinks.get(e.id) ?? null })) : [],
      calendar: permissions.calendar,
    }),
    plan_meeting: (a) => planMeeting(String(a.title ?? ''), String(a.scheduledAt), (a.eventId as string) || undefined),
    start_planned: (a) => {
      const s = find(String(a.id));
      if (s.meeting.status !== 'planned') throw 'Cette réunion n’est pas une réunion prévue.';
      s.meeting.started_at = iso(new Date());
      return handlers.start_meeting({ inPerson: !!a.inPerson });
    },
    get_participants: (a) => clone(participants.get(String(a.id)) ?? []),
    set_participants: (a) => {
      const list = (a.participants as Participant[]).filter((p) => p.name.trim());
      participants.set(String(a.id), list);
      return clone(list);
    },
    prepare_questions: () => (requireAgentFeatures(), [
      'Quel est l’objectif principal de cette réunion ?',
      'Quelles décisions doivent être prises ?',
      'Y a-t-il des chiffres ou des dates à surveiller ?',
    ]),
    prepare_apply: (a) => {
      requireAgentFeatures();
      const c = ctxOf(String(a.id));
      const lines = (a.answers as { question: string; answer: string }[]).filter((x) => x.answer.trim()).map((x) => `- ${x.answer.trim()}`);
      if (!lines.length) throw 'Aucune réponse.';
      c.text = [c.text.trim(), `Préparation\n${lines.join('\n')}`].filter(Boolean).join('\n\n');
      return clone(c);
    },
    check_update: () => {
      updateStatus.checked_at = iso(new Date());
      emitUpdate();
      return clone(updateStatus);
    },
    install_update: (a) => {
      if (liveStore()) throw 'Une réunion est en cours : installez la mise à jour après la réunion.';
      if (!updateStatus.available) throw 'Aucune nouvelle version à installer.';
      if (!updateStatus.can_install && !(a.prebuilt && updateStatus.prebuilt_fallback)) throw updateStatus.message ?? 'Installation impossible.';
      updateStatus.state = 'installing';
      updateStatus.message = `Installation de Sténo ${updateStatus.latest}… (quelques minutes)`;
      emitUpdate();
      setTimeout(() => {
        updateStatus.state = 'installed';
        updateStatus.message = `Sténo ${updateStatus.latest} est installé : redémarrez pour l'utiliser.`;
        emitUpdate();
      }, 1500);
      return null;
    },
    restart_app: () => {
      Object.assign(updateStatus, { current: updateStatus.latest, available: false, state: 'idle', message: null });
      emitUpdate();
      return null;
    },
    get_meeting_context: (a) => {
      const p = pendingReports.get(String(a.id));
      const q = quotaWaits.get(String(a.id));
      const c = clone(ctxOf(String(a.id)));
      const pid = projectOfMeeting(String(a.id));
      const fromProject = !c.template && pid ? projects.find((x) => x.id === pid)?.template ?? null : null;
      return {
        ...c, report_at: p && p.at > Date.now() + 1000 ? new Date(p.at).toISOString() : null,
        resumable_until: resumableUntil(String(a.id)),
        inherited_template: fromProject, inherited_source: fromProject ? 'project' : null,
        series: meetingSeries.get(String(a.id))?.series ?? null,
        series_title: meetingSeries.get(String(a.id))?.title ?? null,
        series_project_id: seriesLinks.get(meetingSeries.get(String(a.id))?.series ?? '')?.project ?? null,
        quota: q ? { kind: 'report', agent: q.agent, until: new Date(q.until).toISOString() } : null,
        in_progress: [...(runningJobs.get(String(a.id)) ?? [])],
        failure: null,
      };
    },
    retry_with_agent: (a) => {
      const store = find(String(a.id));
      if (store.meeting.confidential) throw 'Réunion confidentielle : aucun appel IA.';
      const q = quotaWaits.get(store.meeting.id);
      if (!q) throw 'Rien n’attend le quota de l’agent.';
      if (!agents.some((x) => x.id === a.agent && x.installed && x.id !== 'custom' && x.name !== q.agent)) throw `Agent indisponible : ${a.agent}`;
      retryAfterQuota(store, Date.now() + 800);
      return null;
    },
    report_now: (a) => {
      const store = find(String(a.id));
      if (quotaWaits.has(store.meeting.id)) retryAfterQuota(store, Date.now() + 800);
      else if (pendingReports.has(store.meeting.id)) scheduleReport(store, Date.now() + 800);
      else if (!runningJobs.get(store.meeting.id)?.has('report')) handlers.regenerate_report({ id: store.meeting.id });
      emit('steno://meetings', null);
      return null;
    },
    set_meeting_context: (a) => {
      const c = ctxOf(String(a.id));
      const t = (a.template as string | null) || null;
      if (t && !templatesList().some((x) => x.id === t)) throw `Format de compte rendu inconnu : ${t}`;
      c.text = String(a.text ?? '').trim();
      c.template = t;
      contextTouched(c.meeting_id);
      return handlers.get_meeting_context({ id: c.meeting_id });
    },
    add_context_file: (a) => {
      const c = ctxOf(String(a.id));
      const name = String(a.name);
      const kind = KINDS[name.split('.').pop()?.toLowerCase() ?? ''];
      if (!kind) throw `Format non pris en charge : « ${name} » (PDF, Excel, CSV, Word, Markdown ou texte)`;
      const size = Math.floor((String(a.data).length * 3) / 4);
      const f: ContextFile = { id: nextFileId++, meeting_id: c.meeting_id, name, kind, size, chars: Math.min(size, 60000), truncated: size > 60000, added_at: iso(new Date()) };
      c.files.push(f);
      contextTouched(c.meeting_id);
      return clone(f);
    },
    delete_context_file: (a) => {
      for (const c of contexts.values()) c.files = c.files.filter((f) => f.id !== Number(a.fileId));
      return null;
    },
    list_report_templates: () => templatesList(),
    steno_skill_status: () => clone(skillStatus),
    install_steno_skill: () => {
      for (const t of skillStatus.targets) t.state = 'current';
      // `?mcpError` : the agent's CLI refuses to declare the server, and says why.
      const fail = typeof location !== 'undefined' && new URLSearchParams(location.search).has('mcpError');
      for (const m of skillStatus.mcp) {
        m.registered = !fail;
        m.error = fail ? 'error: unknown option \'--scope\'' : undefined;
        if (!fail) m.stale = undefined;
      }
      return clone(skillStatus);
    },
    template_from_example: (a) => {
      requireAgentFeatures();
      if (String(a.example ?? '').trim().length < 40) throw 'Exemple trop court : collez un compte rendu complet.';
      return {
        name: 'Note de synthèse',
        instructions:
          'Commence par « ## En bref » (3 puces). Puis « ## Décisions » et « ## Actions » (`**Qui** — quoi — échéance`). Ton direct, 20 lignes au plus.',
      };
    },
    delete_segment: (a) => {
      const id = Number(a.id);
      const s = meetings.find((x) => x.segments.some((g) => g.id === id));
      if (!s) throw 'Phrase introuvable.';
      s.segments = s.segments.filter((g) => g.id !== id);
      emit('steno://segment_deleted', { meeting_id: s.meeting.id, id });
      return null;
    },
    delete_all_data: () => {
      if (liveStore()) throw 'Arrêtez l’écoute avant de tout supprimer.';
      meetings = [];
      projects = [];
      historyRequests = [];
      repos = [];
      connectors = [];
      shareIds.clear();
      importedAt.clear();
      imports.clear();
      merges.clear();
      live.state = 'idle';
      live.meeting = null;
      emitLive();
      emit('steno://meetings', null);
      return null;
    },
  };

  const backend: Backend = {
    async invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
      await sleep(25 + Math.random() * 40);
      const h = handlers[cmd];
      if (!h) throw `Commande inconnue du faux backend : ${cmd}`;
      return (await h(args)) as T;
    },
    async listen(name, cb): Promise<Unlisten> {
      let set = listeners.get(name);
      if (!set) listeners.set(name, (set = new Set()));
      const fn = cb as (p: unknown) => void;
      set.add(fn);
      return () => set!.delete(fn);
    },
    async openMain(route) {
      if (route) location.hash = '#' + route;
      else if (location.hash.startsWith('#/tray')) location.hash = '#/meetings';
    },
    async hideCurrent() {},
    async openExternal(url) {
      console.info('[mock] lien externe ignoré :', url);
    },
    async audioUrl(meetingId) {
      return silentWavUrl(Math.min(audioOf(meetingId).duration_s || 60, 1_800));
    },
  };

  // Exposé pour le débogage dans la console du navigateur (mode faux backend uniquement).
  const mockApi = {
    emit,
    live,
    get meetings() { return meetings; },
    /** Simule une phrase entendue (par défaut sur le micro) pendant l'écoute. */
    say(text: string, speaker = 'Moi') {
      const store = liveStore();
      if (!store || live.state !== 'listening') return false;
      hear(store, speaker, text);
      return true;
    },
    /**
     * Simule le début d'un appel dans une app de visio (`slack`, `zoom`…), ou sa fin avec
     * `app = null`. Aucun effet sur l'écoute ; une app désactivée dans les réglages est ignorée.
     */
    call(app: string | null, title: string | null = null): boolean {
      if (app && !settings.audio.call_apps.some((a) => a.id === app && a.enabled)) return false;
      live.call = app ? { active: true, app, app_name: appName(app), title } : { active: false, app: null, app_name: null, title: null };
      emitLive();
      return true;
    },
    /** Simule le débranchement (ou le rebranchement avec `false`) d'un périphérique audio. */
    unplug(id: string, out = true): void {
      if (out) unplugged.add(id);
      else unplugged.delete(id);
    },
    /** Simule un quota d'agent épuisé : le compte rendu de la réunion attend `minutes` avant un nouvel essai. */
    quota(id: string, minutes = 15, agent = 'Claude Code'): void {
      waitForQuota(find(id), agent, minutes);
    },
    /** Starts listening as the desktop shortcut or the menu bar would (no window involved). */
    startListening(): boolean {
      if (liveStore()) return false;
      handlers.start_meeting({});
      return true;
    },
    /** Raccourci : appel Teams (ou fin d'appel avec `false`). */
    teams(active: boolean, title: string | null = TEAMS_TITLE): boolean {
      return mockApi.call(active ? 'teams' : null, active ? title : null);
    },
  };
  (window as unknown as { __stenoMock?: unknown }).__stenoMock = mockApi;
  return backend;
}
