// Types de l'API de l'app — copie fidèle de docs/contracts.md §5 (et §4 pour Settings).

export type Channel = 'me' | 'them';

export type Meeting = {
  id: string;
  title: string | null;
  title_source: string | null;
  started_at: string;
  ended_at: string | null;
  status: 'planned' | 'live' | 'ended' | 'processing' | 'done' | 'error';
  confidential: boolean;
  agent_provider: string | null;
  /** `null` for a meeting with no mode stored. */
  correlation: 'off' | 'on_demand' | 'auto' | null;
  /** Agent session of the meeting; the interface does not use it. */
  agent_session_id?: string | null;
  /** Identifiant de l'app de l'appel (teams, slack…) ; `null` si l'écoute a démarré sans appel. */
  call_app: string | null;
  /** Projet de la réunion (un au plus) ; `null` ou absent : sans projet. */
  project_id?: number | null;
};

export type MeetingSummary = Meeting & {
  correlated: boolean;
  open_actions: number;
  segment_count: number;
  snippet: string | null;
};

export type Segment = {
  id: number;
  meeting_id: string;
  seq: number;
  ts: string;
  t0: number | null;
  t1: number | null;
  channel: Channel;
  speaker: string;
  text: string;
  private: boolean;
  is_echo: boolean;
  request_id: string | null;
};

export type Speaker = { label: string; display_name: string | null };

/** A line of the notepad (#944). `text` is Markdown as typed: a `#` heading or a `-` list item keeps the outline. */
/** A sentence of an extract, read from the transcript as it is now. */
export type ExtractSentence = {
  segment_id: number;
  ts: string;
  t0: number | null;
  t1: number | null;
  /** The speaker's label (`Moi`, `Eux-2`…). */
  speaker: string;
  /** The name the user gave that speaker, if any. */
  display_name: string | null;
  text: string;
};

/**
 * A passage of a meeting's transcript the user saved (issue #947): it points at its sentences
 * (never an aside or an echo), so a retranscription or a renamed speaker shows in it.
 */
export type Extract = {
  id: number;
  meeting_id: string;
  meeting_title: string | null;
  meeting_started_at: string;
  project_id: number | null;
  /** Start and end of the passage on the transcript's timeline (seconds); null without times. */
  t0: number | null;
  t1: number | null;
  /** The user's one-line title or comment. */
  title: string | null;
  created_at: string;
  updated_at: string;
  /** Empty when the passage is no longer in the transcript. */
  sentences: ExtractSentence[];
};

export type Note = {
  id: number;
  meeting_id: string;
  /** When it was started (RFC 3339). */
  ts: string;
  text: string;
  source: 'user' | 'voice' | 'shared';
  /** Seconds on the transcript's timeline when started while listening; null after the meeting. */
  at_s: number | null;
  /** `mark`: "mark this moment" (`text`: an optional label). */
  kind: 'text' | 'mark';
  /** Started during an aside: shown to the user only. */
  private: boolean;
};

export type RequestStatus = 'queued' | 'running' | 'done' | 'error' | 'cancelled' | 'refused';
export type Intent = 'search' | 'check' | 'note' | 'recap' | 'cancel' | 'stop' | 'history';
export type Tier = 'quick' | 'search' | 'summary';

export type Request = {
  id: string;
  meeting_id: string | null;
  created_at: string;
  origin: 'voice' | 'text' | 'hotkey' | 'cli';
  intent: Intent;
  query: string;
  context_seconds: number | null;
  tier: Tier;
  status: RequestStatus;
  started_at: string | null;
  finished_at: string | null;
  error: string | null;
  summary: string | null;
  answer_md: string | null;
  tools_used: string[];
  /** Question sur les réunions de ce projet seulement. */
  project_id?: number | null;
};

export type Report = {
  meeting_id: string;
  markdown: string;
  generated_at: string;
  provider: string | null;
  model: string | null;
  correlated: boolean;
  version: number;
};

export type ReportVersion = { version: number; generated_at: string; correlated: boolean };

export type ReportRef = {
  id: number;
  kind: string;
  ref: string;
  title: string | null;
  url: string | null;
  verified: boolean;
  note: string | null;
};

export type Decision = {
  id: number;
  meeting_id: string;
  text: string;
  created_at: string;
  /** Réunion du projet dont une décision a remplacé celle-ci ; absent tant qu'elle tient. */
  replaced_in?: string | null;
  /** Texte de la décision qui l'a remplacée. */
  replaced_by?: string | null;
  /** Title of its meeting, given by `list_decisions` only. */
  meeting_title?: string | null;
};

export type Action = {
  id: number;
  meeting_id: string;
  owner: string | null;
  /** Name given to the owner's speaker label in its meeting, when there is one (listed actions). */
  owner_display_name?: string | null;
  text: string;
  due: string | null;
  status: 'open' | 'done';
  meeting_title?: string | null;
  meeting_started_at?: string;
  /** Dernière vérification par l'agent : une proposition que l'utilisateur confirme. */
  check?: ActionCheck;
};

export type ActionCheck = {
  status: 'done' | 'in_progress' | 'not_started' | 'unknown';
  evidence: string;
  url: string | null;
  checked_at: string;
};

export type Draft = { id: number; kind: string; target: string | null; body: string; created_at: string };

export type MeetingDetail = {
  meeting: Meeting;
  speakers: Speaker[];
  notes: Note[];
  requests: Request[];
  report: Report | null;
  report_versions: ReportVersion[];
  refs: ReportRef[];
  decisions: Decision[];
  actions: Action[];
  drafts: Draft[];
  /** Origin of a meeting imported from a `.steno` file; absent for the user's own meetings. */
  import?: MeetingImport | null;
};

export type MeetingImport = {
  /** Name of the person who shared it, when the file gives one. */
  from: string | null;
  imported_at: string;
  /** When the file was written (its revision), RFC 3339 UTC. */
  exported_at: string;
};

/** What a `.steno` file holds, a meeting or a project (`inspect_meeting_file`); nothing is written. */
export type SharePreview = {
  kind: 'meeting' | 'project';
  sender: string | null;
  exported_at: string;
  transcript: boolean;
  meetings: SharedMeetingPreview[];
  /** A meeting file: the local meeting it already is. Always `null` for a project file (each meeting says it). */
  existing: ExistingMeeting | null;
  /** A project file: its project, and the local project that has its share id; `null` for a meeting file. */
  project?: SharedProjectPreview | null;
  /**
   * A meeting file not here yet: the user's meetings that took place at the same time, where it may
   * be merged (the longest overlap first). Empty otherwise.
   */
  merge_candidates?: MergeCandidate[];
};

/**
 * The local meeting a shared one already is (the user's own, one imported before, or the one it was
 * merged into: `merged`). `from`: sender named by the file it was imported (or merged) from (`null`
 * for the user's own meeting). Names are free text, informative only: show both before the user
 * chooses to update.
 */
export type ExistingMeeting = { meeting_id: string; newer: boolean; from: string | null; merged?: boolean };

/** A meeting of the user's that took place while the file's meeting did: where it may be merged. */
export type MergeCandidate = {
  meeting_id: string;
  title: string | null;
  started_at: string;
  ended_at: string | null;
  /** Whole seconds both meetings lasted at the same time. */
  overlap_seconds: number;
  confidential: boolean;
};

/** A meeting file merged into one of the user's meetings (`merge_meeting_file`). */
export type MergeOutcome = {
  meeting_id: string;
  sentences_added: number;
  /** Sentences of the file the meeting already had (its own kept). */
  sentences_skipped_as_duplicates: number;
  actions_added: number;
  decisions_added: number;
  refs_added: number;
  /** A new summary is queued (as « Régénérer » does). */
  summary_queued: boolean;
};

export type SharedMeetingPreview = {
  share_id: string;
  title: string;
  started_at: string;
  ended_at: string | null;
  segments: number;
  decisions: number;
  actions: number;
  /** The summary's links to code and tools. */
  refs: number;
  /** The local meeting it already is. */
  existing?: ExistingMeeting | null;
};

/** The project of a `.steno` project file, and the local project that has its share id (where its meetings go by default). */
export type SharedProjectPreview = {
  share_id: string;
  name: string;
  existing: { project_id: number; name: string; archived: boolean } | null;
};

export type ImportOutcome = { meeting_id: string; status: 'created' | 'existing' | 'updated' };

/** A meeting of a project left out of its `.steno` file, named before the file is written. */
export type LeftOutMeeting = { meeting_id: string; title: string | null; started_at: string; reason: 'confidential' | 'live' };

/** What a project's `.steno` file would hold now (`preview_project_file`); nothing is written. */
export type ProjectFilePreview = { meetings: number; left_out: LeftOutMeeting[] };

/** A project's `.steno` file (`export_project_file`): the file in base64 and the meetings left out of it. */
export type ProjectFileExport = { data: string; left_out: LeftOutMeeting[] };

/** A project file imported: the project (`project_created`: made by this import) and each of its meetings. */
export type ProjectImportOutcome = { project_id: number; project_created: boolean; meetings: ImportOutcome[] };

/** Why an item of a bulk deletion is left out. */
export type BulkSkipReason = 'live' | 'planned' | 'not_found' | 'failed';

/** An item left out of a bulk deletion: never deleted, never silently. */
export type BulkSkipped<Id> = {
  id: Id;
  /** The meeting's title or the project's name; `null` when there is none, or not found. */
  title: string | null;
  reason: BulkSkipReason;
};

/**
 * Several meetings (`Id` = string) or projects (`Id` = number) deleted at once, or what would be
 * (preview): `deleted` in the order given, `skipped` with the reason.
 */
export type BulkOutcome<Id> = {
  deleted: Id[];
  skipped: BulkSkipped<Id>[];
  /** Projects only: meetings of the deleted projects, deleted with them or detached. */
  meetings?: number;
};

/** A `.steno` file read from a path (`open_meeting_file`): its content, imported as previewed. */
export type OpenedMeetingFile = {
  /** The file as read, in base64: what `import_meeting_file` takes. */
  data: string;
  preview: SharePreview;
};

/** The items shared at once in one archive: meetings, or projects (with their meetings). */
export type ShareSelection = { meetingIds: string[] } | { projectIds: number[] };

/** A selected item left out of the archive, named before it is written. */
export type SelectionLeftOut = {
  /** The meeting's id, or the project's. */
  id: string | number;
  /** The meeting's title or the project's name; `null` when there is none, or not found. */
  title: string | null;
  reason: 'confidential' | 'planned' | 'live' | 'not_found';
};

/** What sharing a selection does (`preview_share_selection`: nothing written; or once written). */
export type SelectionShare = {
  /** `.steno` files in the archive: one per meeting, or per project. */
  files: number;
  left_out: SelectionLeftOut[];
  /** Projects only: their meetings left out of their files. */
  meetings_left_out: LeftOutMeeting[];
};

/** The archive of a selection (`export_selection_archive`), in base64, with its proposed name. */
export type SelectionArchive = SelectionShare & { data: string; name: string };

/** The archive of a selection saved by the app (`save_selection_archive`). */
export type SavedSelectionArchive = SelectionShare & { path: string };

/** A `.steno` file of an archive (`inspect_archive`): what it holds, or why it cannot be read. */
export type ArchiveFilePreview = { name: string; preview: SharePreview | null; error: string | null };

/** What an archive of `.steno` files holds, file by file, in its order. */
export type ArchivePreview = { files: ArchiveFilePreview[] };

/** What importing a file of an archive did: a meeting file, a project file, or why it was not imported. */
export type ArchiveFileOutcome = {
  name: string;
  meeting: ImportOutcome | null;
  project: ProjectImportOutcome | null;
  error: string | null;
};

/** What importing an archive did (`import_archive`), file by file. */
export type ArchiveImportOutcome = { files: ArchiveFileOutcome[] };

export type SearchHit = {
  meeting_id: string;
  title: string | null;
  started_at: string;
  kind: 'segment' | 'report' | 'note' | 'extract';
  snippet: string;
  ts: string | null;
  /** The sentence a `segment` hit comes from, or an `extract` hit's first one (the transcript opens at it); null for a report. */
  segment_id: number | null;
  /** The extract an `extract` hit is; absent for the other kinds. */
  extract_id?: number | null;
};

export type LiveState = {
  state: 'idle' | 'listening' | 'paused' | 'processing';
  meeting: Meeting | null;
  levels: { me: number; them: number };
  aside: boolean;
  /** Micro coupé dans Sténo : vos paroles ne sont pas transcrites. */
  mic_muted: boolean;
  sidecar: 'running' | 'starting' | 'stopped' | 'missing' | 'error';
  last_error: string | null;
  pending_requests: number;
  /** Appel en cours dans une app de visio surveillée. N'entraîne jamais de démarrage automatique. */
  call: LiveCall;
  /** The meeting being listened to keeps its audio once it ends (D-004): shown while on. */
  keep_audio: boolean;
};

/** Kept audio of a meeting (D-004). Never the audio itself: the player reads it from its own address. */
export type MeetingAudio = {
  meeting_id: string;
  /** `on`: kept once the meeting ends; `failed`: see `error`. */
  state: 'off' | 'on' | 'kept' | 'failed';
  /** Size on disk, in bytes. */
  bytes: number;
  /** Length, asides cut. */
  duration_s: number;
  mime: string | null;
  /** Spans of the sentence clock cut from the file (asides). */
  cuts: [number, number][];
  error: string | null;
  /** Sentences the audio has nothing for (merged from a received `.steno` file): never played. */
  no_audio: number[];
};

export type LiveCall = { active: boolean; app: string | null; app_name: string | null; title: string | null };

export type AgentInfo = {
  id: string;
  name: string;
  support: 'supported' | 'experimental' | 'generic';
  installed: boolean;
  version: string | null;
  error: string | null;
  capabilities: {
    resume_session: boolean;
    stream_json: boolean;
    read_only_files: boolean;
    tool_deny_list: boolean;
    extra_dirs: boolean;
    /** Sténo ne limite pas les fichiers lus par cet agent : un avertissement s’affiche quand on le choisit. */
    reads_any_file: boolean;
    /** L’agent peut écrire des fichiers malgré la lecture seule demandée par Sténo (D-008) : avertissement, sans blocage. */
    may_write_files: boolean;
  };
  /** Niveaux de réflexion acceptés par le CLI (ex. low…max) ; vide = non réglable. */
  efforts: string[];
  /** `true` : `list_models` interroge le CLI ; `false` : suggestions et saisie libre. */
  lists_models: boolean;
};

/** Modèle proposé par `list_models` (la saisie libre reste possible). */
export type ModelInfo = { id: string; name: string; note: string | null };

/** Périphérique audio (UID Core Audio stable d'un branchement à l'autre). */
export type AudioDevice = {
  id: string;
  name: string;
  /** Périphérique par défaut du système. */
  default: boolean;
  transport: 'builtin' | 'usb' | 'bluetooth' | 'virtual' | 'aggregate' | 'other';
};
export type AudioDevices = { inputs: AudioDevice[]; outputs: AudioDevice[] };

export type Connector = {
  id: number;
  provider: string;
  name: string;
  status: string;
  detected_at: string;
  use_live: boolean;
  use_correlation: boolean;
  write_blockable: boolean;
};

export type Repo = {
  id: number;
  label: string;
  path: string;
  use_live: boolean;
  use_correlation: boolean;
  exclude_globs: string;
};

export type WakeCheck = {
  warnings: string[];
  errors: string[];
  syllables: number;
  history_count: number;
  meetings_scanned: number;
};

export type VariantCheck = { accepted: string[]; rejected: { variant: string; reason: string }[] };

export type WakeDetect = { detected: boolean; intent: string | null; query: string | null };

/** What `wake_test_record` heard. */
export type WakeText = { text: string };

/** Droits demandés par Sténo (macOS ; sous Linux, seul l'état de la capture micro / audio des apps compte). */
export type PermissionKind = 'microphone' | 'system_audio' | 'accessibility' | 'calendar';
export type PermissionValue = 'granted' | 'denied' | 'unknown';
export type Permissions = Record<PermissionKind, PermissionValue> & {
  /** Capture audio démarrée : état à jour, demandes possibles. */
  available: boolean;
  /** Système du cœur (absent d'un cœur plus ancien). */
  platform?: 'macos' | 'linux' | 'windows' | 'other';
  /** Linux : serveur son joignable (« PulseAudio (on PipeWire 1.0.5) »), `null` s'il est introuvable. */
  sound_server?: string | null;
  /** Session graphique : `wayland`, `x11`, `null` si inconnue. */
  session?: string | null;
  /** Raccourcis globaux utilisables (`false` sous Wayland), `null` si l'app ne l'a pas encore indiqué. */
  global_shortcuts?: boolean | null;
  /** Ligne de commande de l'app à compléter par `--toggle`, `--aside`, `--note` ou `--show`. */
  app_command?: string | null;
};

export type DoctorItem = {
  name: string;
  status: 'ok' | 'warn' | 'error';
  message: string;
  fix: string | null;
};

export type TestAgentResult = { ok: boolean; message: string; duration_ms: number };

// --- Réglages (contracts.md §4) ---

export type VoiceVerbs = {
  search: string[];
  check: string[];
  note: string[];
  recap: string[];
  cancel: string[];
  stop: string[];
};

/** App de visio surveillée (réglage `audio.call_apps`). */
export type CallApp = {
  id: string;
  name: string;
  /** macOS : préfixes d'identifiant de bundle (auxiliaires compris). Linux : nom d'exécutable ou identifiant Flatpak / Snap (préfixe, sans casse). */
  bundles: string[];
  enabled: boolean;
  /** Navigateur : tout le son du navigateur est capté, autres onglets compris. */
  browser: boolean;
};

/** Choix pour un usage (contracts.md §4 `agent.tiers`) ; chaînes vides = défaut. */
export type AgentTier = {
  /** Vide = agent par défaut (`agent.provider`). */
  agent: string;
  /** Vide = modèle par défaut du CLI ; texte libre accepté. */
  model: string;
  /** Niveau de réflexion ; vide = défaut du CLI. */
  effort: string;
};
export type AgentTiers = { search: AgentTier; summary: AgentTier; quick: AgentTier };

export type Settings = {
  agent: {
    provider: string;
    /** Choix par usage : recherches, compte rendu, notes et récapitulatifs. */
    tiers: AgentTiers;
    /** Ancien format (modèle par niveau pour l'agent par défaut) : n'est plus affiché, conservé tel quel. */
    models: { quick: string; search: string; summary: string };
    custom_command: string;
    allow_api_key: boolean;
    max_parallel: number;
    timeouts_s: { quick: number; search: number; summary: number };
    live_tool_budget: number;
    live_context_seconds: number;
    /** Recherches : l'agent peut utiliser les skills de l'utilisateur (Claude Code). */
    use_skills: boolean;
    /** Agent de secours quand le quota de l'agent choisi est épuisé (identifiant ; vide = désactivé). */
    quota_backup?: string;
    /** Modèle local (identifiant du catalogue) qui rédige les comptes rendus avec l'agent `local` ; vide = celui par défaut. */
    local_model: string;
  };
  voice: {
    wake_word: string;
    strict: boolean;
    prefixes: string[];
    variants: string[];
    verbs: VoiceVerbs;
    feedback: 'none' | 'system' | 'headset';
    /** UID de la sortie où jouer le signal ; `null` = sortie par défaut. */
    feedback_device: string | null;
  };
  audio: {
    /** Proposer de démarrer l'écoute quand un appel commence dans une app surveillée (notification seulement). */
    auto_detect_calls: boolean;
    /** UID du micro choisi ; `null` = micro par défaut du système. */
    input_device: string | null;
    /** Nom du micro au moment du choix (affiché s'il est débranché). */
    input_device_name: string | null;
    /** Apps de visio surveillées. */
    call_apps: CallApp[];
    silence_ms: number;
    vocabulary: string[];
    shortcuts: { toggle: string; aside: string; quick_note: string; mark: string };
    /** Retranscription de fin de réunion, langue imposée (`fr`…) ; `off` = transcription du direct. `auto` (default): the interface language. */
    final_transcription?: string;
    /** macOS: island at the top centre of the screen while listening (the core fills it in: on by default). */
    island: boolean;
  };
  correlation: { mode: 'off' | 'on_demand' | 'auto'; budget: number; exclude_words: string[] };
  privacy: {
    audio_retention_days: number;
    transcript_retention_days: number | null;
    auto_export_dir: string | null;
    /** Note-vault format (Obsidian…) of the automatic export: readable names, YAML header, tasks. */
    auto_export_vault: boolean;
    /** Note-vault format: [[wikilinks]] to the project and the participants. */
    auto_export_wikilinks: boolean;
    excluded_titles: string[];
    /** Rappeler, au début de l'écoute, de prévenir les participants. */
    consent_reminder: boolean;
    /** Message d'information à coller dans le chat de l'appel. */
    consent_message: string;
    /** Compte rendu par l'IA locale pour les réunions confidentielles (D-001), si un modèle est téléchargé. */
    confidential_local_summary: boolean;
    /** New meetings keep their audio to play it from the transcript (D-004). Off by default. */
    keep_meeting_audio: boolean;
  };
  profile: {
    name: string;
    role: string;
    team: string;
    jira_key_pattern: string;
    theme?: 'auto' | 'light' | 'dark';
    /** Colour theme (`COLOR_THEMES` in `themes.ts`), light or dark as `theme` says. */
    color_theme?: string;
    /** Dock (macOS) or window (Linux) icon (`theme` or one of `APP_ICONS` in `appIcons.ts`). */
    app_icon?: string;
    language?: 'auto' | 'fr' | 'en';
    /** Desktop app: start at login, in the menu bar without a window (`null` until chosen). */
    launch_at_login?: boolean | null;
    /** The `/` key alone jumps to the search field (WCAG 2.1.4: can be turned off). */
    slash_search?: boolean;
  };
  /** Comptes rendus : format par défaut, contexte proposé à l'arrêt, formats perso (enregistrés sur cet ordinateur). */
  report: ReportSettings;
  /** Mises à jour : vérification (API GitHub publique) et installation automatique hors réunion. */
  updates?: { check: boolean; auto_install: boolean };
};

export type CustomTemplate = { id: string; name: string; instructions: string };
export type ReportSettings = { default_template: string; ask_context_on_stop: boolean; auto_summary: boolean; context_delay_s: number; templates: CustomTemplate[] };

/** Format de compte rendu : intégré (`builtin`) ou perso. */
export type ReportTemplate = { id: string; name: string; description: string; instructions: string; builtin: boolean };
/** Skill « Sténo » et serveur MCP dans les agents de l'utilisateur. */
export type SkillStatus = {
  targets: { agents: string; path: string; state: 'missing' | 'current' | 'outdated' }[];
  /** `error` : ce que le CLI de l'agent a répondu au dernier essai de déclaration, s'il a échoué.
   * `stale`: the command the agent runs instead of the current `steno mcp` (`registered` is then false). */
  mcp: { agent: string; registered: boolean; error?: string; stale?: string }[];
  /** Agents present whose `steno` MCP server must be added by hand (OpenCode). */
  manual: string[];
  cli: string | null;
};
/** Format proposé par l'agent à partir d'un exemple. */
export type TemplateDraft = { name: string; instructions: string };

export type ContextFile = {
  id: number;
  meeting_id: string;
  name: string;
  kind: 'pdf' | 'tableur' | 'csv' | 'document' | 'texte' | string;
  size: number;
  chars: number;
  truncated: boolean;
  added_at: string;
};

/** Contexte d'une réunion : texte libre, format choisi (`null` = défaut) et documents joints. */
export type MeetingContext = {
  meeting_id: string;
  text: string;
  template: string | null;
  files: ContextFile[];
  /** Until when (UTC) the meeting may be resumed; `null` when it may not. */
  resumable_until?: string | null;
  /** Heure (UTC) de départ de la rédaction si elle attend encore le délai de contexte. */
  report_at?: string | null;
  /** Format repris quand aucun n'est choisi ici : celui du projet, sinon de la dernière réunion du même titre. */
  inherited_template?: string | null;
  /** Origine de `inherited_template`. */
  inherited_source?: 'project' | 'title' | null;
  /** Série du calendrier de l'événement récurrent d'où vient la réunion, son titre, et le projet auquel elle est rattachée. */
  series?: string | null;
  series_title?: string | null;
  series_project_id?: number | null;
  /** Le compte rendu ou la corrélation attend le retour du quota de l'agent. */
  quota?: QuotaWait | null;
  /** Summary and correlation being written, or queued to start now (not those waiting for `report_at` or `quota`). */
  in_progress?: ('report' | 'correlate')[];
  /** The meeting's last summary or correlation, when it failed: which, and why (in the user's language). */
  failure?: JobFailure | null;
};

export type JobFailure = {
  kind: 'report' | 'correlate';
  error: string;
};

/** Tâche en attente du quota de l'agent : laquelle, l'agent (nom affiché) et le prochain essai (UTC). */
export type QuotaWait = {
  kind: 'report' | 'correlate';
  agent: string;
  until: string;
};

export type MeetingFilter = {
  query?: string;
  from?: string;
  to?: string;
  correlated?: boolean;
  openActions?: boolean;
  /** `false`: leaves out the planned meetings; `true`: only them. */
  planned?: boolean;
  /** Réunions de ce projet seulement. */
  projectId?: number;
  /** Réunions sans projet seulement (ignoré avec `projectId`). */
  noProject?: boolean;
  limit?: number;
  offset?: number;
};

/** Participant d'une réunion (invité du calendrier ou saisi). */
export type Participant = { name: string; email: string | null; source: 'calendar' | 'manual' | string };

export type CalendarAttendee = { name: string | null; email: string | null; status: string; organizer: boolean; me: boolean };

/** Événement du calendrier (macOS), avec la réunion prévue qui lui correspond éventuellement. */
export type UpcomingEvent = {
  id: string;
  title: string;
  start: string;
  end: string;
  all_day: boolean;
  location: string | null;
  url: string | null;
  notes: string | null;
  calendar: string | null;
  attendees: CalendarAttendee[];
  /** Recurring series the occurrence belongs to; absent for a one-off event. */
  series?: string;
  meeting_id: string | null;
};

/** Réunions à venir : prévues dans Sténo, et événements du calendrier (selon la permission). */
export type Upcoming = { planned: Meeting[]; events: UpcomingEvent[]; calendar: 'granted' | 'denied' | 'unknown' | 'unavailable' | string };

export type PrepAnswer = { question: string; answer: string };

/** État des mises à jour (version publiée, installation depuis les sources). */
export type UpdateStatus = {
  current: string;
  latest: string | null;
  available: boolean;
  url: string | null;
  notes: string | null;
  published_at: string | null;
  checked_at: string | null;
  state: 'idle' | 'checking' | 'installing' | 'installed' | 'error';
  message: string | null;
  source_dir: string | null;
  can_install: boolean;
  /** Built from source but the sources cannot be updated: the verified prebuilt release can replace it, after confirmation. */
  prebuilt_fallback: boolean;
  log_path: string | null;
};

export type ActionFilter = { status?: 'open' | 'done'; owner?: string; from?: string; to?: string; projectId?: number };

// --- Projets ---

/** Projet : réunions regroupées à la main, avec un contexte de base et un format communs. */
export type Project = {
  id: number;
  name: string;
  /** Contexte de base (texte libre), envoyé avec chaque réunion du projet. */
  context: string;
  /** Format du compte rendu (`null` = défaut des réglages). */
  template: string | null;
  archived: boolean;
  created_at: string;
  updated_at: string | null;
  /** Langue parlée des réunions (code ISO), `null` = celle des réglages. */
  language?: string | null;
  /** Dépôts lisibles (identifiants) parmi ceux cochés dans les réglages ; `null` = tous. */
  repo_ids?: number[] | null;
  /** Connecteurs (noms) parmi ceux cochés dans les réglages ; `null` = tous. */
  connectors?: string[] | null;
  /** Corrélation des réunions du projet ; `null` = celle de la réunion. */
  correlation?: 'off' | 'on_demand' | 'auto' | null;
  /** Projet confidentiel : ses réunions le sont aussi. */
  confidential?: boolean;
  /** Conservation des transcriptions (jours), jamais plus longue que celle des réglages. */
  retention_days?: number | null;
  /** Agent, modèle et réflexion par usage pour les réunions du projet ; champs vides = réglages. */
  agent?: AgentTiers | null;
};
/** Réglages qui restreignent les réglages globaux pour un projet. */
export type ProjectSettings = {
  repoIds: number[] | null;
  connectors: string[] | null;
  correlation: 'off' | 'on_demand' | 'auto' | null;
  confidential: boolean;
  retentionDays: number | null;
  agent?: AgentTiers | null;
};
export type ProjectSummary = Project & {
  meeting_count: number;
  open_actions: number;
  last_meeting_at: string | null;
  next_meeting_at: string | null;
};
export type ProjectFile = Omit<ContextFile, 'meeting_id'> & { project_id: number };
export type ProjectDetail = Project & {
  files: ProjectFile[];
  /** Caractères du texte des documents. */
  doc_chars: number;
  /** Caractères de documents envoyés avec chaque compte rendu ; au-delà, les derniers sont laissés de côté. */
  doc_limit: number;
  /** État du projet rédigé par l'agent ; absent tant qu'on ne l'a pas demandé. */
  status?: ProjectStatus | null;
  /** Séries du calendrier dont les occurrences rejoignent le projet. */
  series?: { series: string; title: string }[];
  /** Last status update while it waits or runs, or when it failed. */
  status_job?: ProjectJob | null;
  /** Last check of the open actions while it waits or runs, or when it failed. */
  check_job?: ProjectJob | null;
};
/** A project's job, shown until a run of it ends well (or is cancelled). */
export type ProjectJob = {
  state: 'pending' | 'running' | 'error';
  /** Why it failed (`error`), or why it waits (`pending`: agent out of quota), in the user's language. */
  error: string | null;
  /** When it failed. */
  finished_at: string | null;
};
/** Brief avant une réunion du projet, sans IA. */
export type ProjectBrief = {
  /** Dernière réunion du projet avant celle qu'on prépare (ou avant maintenant). */
  last_meeting: { id: string; title: string | null; started_at: string } | null;
  /** Ses décisions encore valables. */
  decisions: Decision[];
  /** Section « Questions ouvertes » de son compte rendu (markdown). */
  questions: string;
  /** Actions ouvertes du projet, avec leur vérification. */
  actions: Action[];
};
export type ProjectStatus = {
  markdown: string;
  updated_at: string;
  /** Nouveau contexte de base proposé par l'agent, appliqué seulement si on l'accepte. */
  context_proposal: string | null;
  /** Un compte rendu du projet a été rédigé depuis. */
  stale: boolean;
};
/** Réunions sans projet au même titre (dates et numéros mis à part) : projet à créer ou à rejoindre. */
export type ProjectSuggestion = {
  key: string;
  name: string;
  /** Projet existant du même nom : les réunions le rejoindraient. */
  project_id: number | null;
  /** De la plus récente à la plus ancienne. */
  meetings: { id: string; title: string | null; started_at: string }[];
};
export type ProjectReport = {
  meeting_id: string;
  title: string | null;
  started_at: string;
  version: number;
  generated_at: string;
  markdown: string;
};

// --- IA locale (comptes rendus) ---

/** Ce que permettent les agents des réglages (`agent_capabilities`). */
export type AgentCapabilities = {
  /** L'IA locale est le moteur principal : elle ne rédige que les comptes rendus. */
  local_only: boolean;
  /** Questions, corrélation, vérification des actions, état du projet, formats, préparation. */
  agent_features: boolean;
  /** Les comptes rendus sont rédigés par l'IA locale. */
  local_summary: boolean;
  /** Une réunion confidentielle a un compte rendu rédigé par l'IA locale (D-001). */
  confidential_summary: boolean;
};

export type LocalModelQuality = { score: number; passed: boolean; minutes: number | null; measured_on: string };

/** Entrée du catalogue (`agent/local-models.json`) et son état sur cette machine. */
export type LocalModelEntry = {
  id: string;
  name: string;
  /** Famille du modèle (Ministral 3, Qwen3…) : les réglages regroupent le catalogue par famille. */
  family: string;
  size_class: 'fast' | 'balanced' | 'best' | string;
  file: string;
  url: string;
  sha256: string;
  /** Octets. */
  size: number;
  license: string;
  author: string;
  languages: string[];
  params_b: number;
  min_ram_gb: number;
  n_ctx: number;
  quality: LocalModelQuality | null;
  installed: boolean;
  /** `ok`, `slow` (sur le processeur) ou `insufficient`. */
  verdict: 'ok' | 'slow' | 'insufficient';
  minutes_per_meeting: number | null;
};

export type LocalDownload = {
  model: string;
  received: number;
  total: number;
  state: 'downloading' | 'verifying' | 'done' | 'failed' | 'cancelled';
  error: string | null;
};

export type LocalModelStatus = {
  /** Modèle choisi dans les réglages. */
  active: string;
  models: LocalModelEntry[];
  /** Le programme `steno-llm` (livré avec l'app) est présent. */
  helper: boolean;
  machine: { ram_gb: number | null; cores: number; apple_silicon: boolean; cpu_supported: boolean };
  download: LocalDownload | null;
  /** Le catalogue vient de `agent/local-models.json` du dossier des données, pas de Sténo. */
  catalog_overridden: boolean;
};

/** An audio or video file before its import (`inspect_recording`): only its name, size and dates are read. */
export type RecordingPreview = {
  /** Absolute, links resolved. */
  path: string;
  file_name: string;
  size: number;
  /** From the file name. */
  title: string;
  /** The file's creation date, local time; `null` when the system does not tell. */
  started_at: string | null;
};

/** The recording import in progress, or the last one since the app started. */
export type RecordingImport = {
  id: string;
  file_name: string;
  title: string;
  state: 'running' | 'done' | 'failed' | 'cancelled';
  stage: 'starting' | 'decode' | 'transcribe' | 'diarize' | 'saving';
  /** Seconds of the file done in this stage, and its length (0 while unknown). */
  done: number;
  total: number;
  sentences: number;
  confidential: boolean;
  meeting_id: string | null;
  /** Why it failed, in the settings' language. */
  error: string | null;
  /** `listening`: cancelled because listening started (`cancelled`); `null` when the user cancelled it. */
  cancelled_by: 'listening' | null;
};

// --- Événements ---

export type EventMap = {
  'steno://live': LiveState;
  'steno://segment': Segment;
  'steno://segment_deleted': { meeting_id: string; id: number };
  'steno://notes': { meeting_id: string };
  'steno://request': Request;
  'steno://report': { meeting_id: string; version: number };
  'steno://meetings': null;
  'steno://update': UpdateStatus;
  'steno://navigate': { route: string };
  'steno://settings': Settings;
  'steno://local-model': LocalDownload;
  'steno://recording-import': RecordingImport;
  /** `.steno` files received from the OS wait for the main window (`take_opened_files`). */
  'steno://opened-files': null;
  /** The user stopped listening: the window after the stop waits (`take_stop_prompt`). */
  'steno://stop-prompt': null;
  /** Sent to the island window (macOS): expanded or not, and the camera notch it merges with (points). */
  'steno://island': { expanded: boolean; notch?: { width: number; height: number } | null };
};
export type EventName = keyof EventMap;
