<script lang="ts">
  import AgentGate from '../lib/components/AgentGate.svelte';
  import DiskReadWarning from '../lib/components/DiskReadWarning.svelte';
  // Page d'un projet : réunions, comptes rendus, actions, décisions et contexte de base
  // (texte, documents, format du compte rendu).
  import { onDestroy, onMount, tick, untrack } from 'svelte';
  import { api, onEvent, onResync, openExternal } from '../lib/api';
  import { router, setQuery, href, navigate } from '../lib/router.svelte';
  import type { Request, Action, ActionCheck, AgentInfo, AgentTier, AgentTiers, Connector, Decision, MeetingSummary, ProjectDetail, ProjectFile, ProjectJob, ProjectReport, ProjectSettings, Repo, ReportTemplate, Settings, Extract, MeetingAudio } from '../lib/types';
  import { agentName } from '../lib/agents';
  import { dayLabel, duration, relDay, shortDate, time, upcomingDay } from '../lib/format';
  import { byStart, groupByDay, isOverdue } from '../lib/group';
  import { isListening } from '../lib/listening';
  import { live } from '../lib/live.svelte';
  import { loadProjects, projects } from '../lib/projects.svelte';
  import { confirmDialog, downloadText, promptDialog, refocusList, slug, toast, toastError } from '../lib/ui.svelte';
  import { initial, ownerName, speakerColor } from '../lib/components/speakers';
  import Icon from '../lib/components/Icon.svelte';
  import Markdown from '../lib/components/Markdown.svelte';
  import Menu, { type MenuItem } from '../lib/components/Menu.svelte';
  import ProjectBrief from '../lib/components/ProjectBrief.svelte';
  import ExtractList from '../lib/components/ExtractList.svelte';
  import RequestCard from '../lib/components/RequestCard.svelte';
  import { i18n, t, tk, tn } from '../lib/i18n.svelte';
  import { SPOKEN_LANGUAGES, cannotRetranscribe, languageName, unlistedLanguage } from '../lib/languages';
  import { isLinux, isWindows } from '../lib/platform';
  import { projectShareItem } from '../lib/stenoFiles.svelte';

  let { id }: { id: number } = $props();

  const ACCEPT = '.pdf,.xlsx,.xlsm,.xls,.ods,.csv,.tsv,.docx,.doc,.rtf,.odt,.html,.htm,.md,.markdown,.txt,.json,.yaml,.yml,.xml,.log';
  const KIND_LABEL: Record<string, string> = { pdf: 'PDF', tableur: tk('Tableur'), csv: 'CSV', document: tk('Document'), texte: tk('Texte') };
  const TABS = [
    { id: 'meetings', label: tk('Réunions') },
    { id: 'status', label: tk('État') },
    { id: 'reports', label: tk('Comptes rendus') },
    { id: 'actions', label: tk('Actions') },
    { id: 'decisions', label: tk('Décisions') },
    { id: 'extracts', label: tk('Extraits') },
    { id: 'context', label: tk('Contexte') },
    { id: 'settings', label: tk('Réglages') },
  ] as const;
  const tab = $derived(TABS.some((x) => x.id === router.route.query.tab) ? router.route.query.tab : 'meetings');

  let project = $state<ProjectDetail | null>(null);
  let error = $state<string | null>(null);
  let meetings = $state<MeetingSummary[]>([]);
  let reports = $state<ProjectReport[]>([]);
  let actions = $state<Action[]>([]);
  let decisions = $state<Decision[]>([]);
  let extracts = $state.raw<Extract[]>([]);
  /** Kept audio of the extracts' meetings (D-004): an extract's audio can be exported from it. */
  let extractAudio = $state.raw<Record<string, MeetingAudio | null>>({});
  let templates = $state<ReportTemplate[]>([]);
  let defaultTemplate = $state('standard');
  let unassigned = $state<MeetingSummary[]>([]);
  let repos = $state<Repo[]>([]);
  let connectors = $state<Connector[]>([]);
  let globalRetention = $state<number | null>(null);
  // Retention choices, none longer than the settings'. A stored value that is none of them (an
  // imported template, settings lowered since) gets its own option, or the select would be blank
  // and the first change would replace it unseen.
  const retentionChoices = $derived.by(() => {
    const days = [7, 30, 90, 180, 365].filter((d) => !globalRetention || d <= globalRetention);
    const cur = project?.retention_days;
    return cur && !days.includes(cur) ? [...days, cur].sort((a, b) => a - b) : days;
  });
  // Every detected agent: a project may still name one that is no longer installed.
  let detectedAgents = $state<AgentInfo[]>([]);
  const agentsList = $derived(detectedAgents.filter((a) => a.installed));
  let defaultAgent = $state('');
  const USES = [
    { id: 'search', label: tk('Recherches et corrélation') },
    { id: 'summary', label: tk('Compte rendu') },
    { id: 'quick', label: tk('Notes et récapitulatifs') },
  ] as const;
  let attachId = $state('');
  /** Meetings asked for at a time, in the Meetings tab and in the attach picker; a button asks for
   * the next, older page. */
  const PAGE = 100;
  /** The last page of the project's meetings, or of the meetings without a project, was full:
   * older ones may follow. */
  let meetingsMore = $state(false);
  let unassignedMore = $state(false);
  /** Meetings without a project loaded so far, live ones included (`unassigned` leaves them out). */
  let unassignedRows = 0;
  let loadingMore = $state(false);
  /** Whole pages covering `n` meetings: a reload keeps as many as are shown, so a list the user
   * extended does not shrink under them. */
  const pages = (n: number) => Math.max(PAGE, Math.ceil(n / PAGE) * PAGE);
  let actionStatus = $state<'open' | 'done' | 'all'>('open');
  let contextText = $state('');
  // Edited and not saved yet: a reload (event from another save) must not put the old text back.
  let contextDirty = false;
  let uploading = $state(0);
  let fileInput: HTMLInputElement | undefined = $state();

  // A reload that started before a save, or was overtaken by a later reload, must not put back
  // an older project.
  let loadSeq = 0;
  let saveSeq = 0;

  /** The kept audio of each meeting with an extract (few of them), for the extracts' audio export. */
  async function loadExtractAudio(list: Extract[], seq: number) {
    const ids = [...new Set(list.map((e) => e.meeting_id))];
    const found = await Promise.all(ids.map((mid) => api.getMeetingAudio(mid).catch(() => null)));
    if (seq === loadSeq) extractAudio = Object.fromEntries(ids.map((mid, i) => [mid, found[i] ?? null]));
  }

  /** The project and what meetings and reports change: on opening, after a save and on the core's
   * events. What only changes elsewhere (settings, templates, repositories, connectors) is read by
   * `loadConfig`, not here. */
  async function load() {
    // An explicit reload makes a pending event-driven one useless.
    clearTimeout(reloadTimer);
    const mine = ++loadSeq;
    const saves = saveSeq;
    const meetingRows = pages(meetings.length);
    const freeRows = pages(unassignedRows);
    try {
      const [p, ms, rs, acts, decs, free, exs] = await Promise.all([
        api.getProject(id),
        api.listMeetings({ projectId: id, limit: meetingRows }),
        api.listProjectReports(id),
        api.listActions({ projectId: id }),
        api.listDecisions(undefined, id),
        api.listMeetings({ noProject: true, limit: freeRows }),
        api.listExtracts({ projectId: id }),
      ]);
      // Le texte en cours de saisie n'est pas écrasé par un rechargement.
      if (!project || (!contextDirty && document.activeElement?.id !== `pctx-${id}`)) contextText = p.context;
      if (mine !== loadSeq) return;
      if (saves === saveSeq && !draft) project = p;
      meetings = ms;
      meetingsMore = ms.length === meetingRows;
      reports = rs;
      actions = acts;
      decisions = decs;
      extracts = exs ?? [];
      void loadExtractAudio(extracts, mine);
      unassigned = free.filter((m) => m.status !== 'live');
      unassignedRows = free.length;
      unassignedMore = free.length === freeRows;
      error = null;
    } catch (e) {
      // Only the first load replaces the page with the error: a failed reload keeps the page the
      // user is reading and editing, and says why. A reload overtaken by a later one says nothing.
      if (!project) error = e instanceof Error ? e.message : String(e);
      else if (mine === loadSeq) toastError(e);
    }
  }

  /** Settings, templates, repositories and connectors: changed on the Settings page, not by a
   * meeting or a report. Read on opening and each time the Settings tab opens. A failure keeps the
   * page and says why. */
  let configSeq = 0;
  let configLoaded = false;
  async function loadConfig() {
    const mine = ++configSeq;
    try {
      const [tl, s, rp, cn] = await Promise.all([
        api.listReportTemplates(),
        api.getSettings() as Promise<Settings>,
        api.listRepos().catch(() => [] as Repo[]),
        api.listConnectors().catch(() => [] as Connector[]),
      ]);
      if (mine !== configSeq) return;
      templates = tl;
      defaultTemplate = s.report?.default_template ?? 'standard';
      globalRetention = s.privacy?.transcript_retention_days ?? null;
      defaultAgent = s.agent?.provider ?? '';
      // Only what is checked in Settings can be kept by a project.
      repos = rp.filter((r) => r.use_live || r.use_correlation);
      connectors = cn.filter((c) => c.write_blockable && c.status !== 'absent' && (c.use_live || c.use_correlation));
      configLoaded = true;
    } catch (e) {
      if (mine === configSeq) toastError(e);
    }
  }
  $effect(() => {
    // Read again when the Settings tab opens; and on the next tab change if the first read failed.
    if (tab === 'settings' || !configLoaded) untrack(() => void loadConfig());
  });

  /** Appends the next page of older meetings: the project's (Meetings tab) or the meetings without a
   * project (attach picker). A reload that starts meanwhile wins: its answer covers the pages shown. */
  async function loadOlder(which: 'project' | 'unassigned') {
    const mine = loadSeq;
    loadingMore = true;
    try {
      const page = await api.listMeetings(
        which === 'project' ? { projectId: id, limit: PAGE, offset: meetings.length } : { noProject: true, limit: PAGE, offset: unassignedRows },
      );
      if (mine !== loadSeq) return;
      // A meeting added meanwhile shifts the pages: never list one twice.
      if (which === 'project') {
        const ids = new Set(meetings.map((m) => m.id));
        meetings = [...meetings, ...page.filter((m) => !ids.has(m.id))];
        meetingsMore = page.length === PAGE;
      } else {
        const ids = new Set(unassigned.map((m) => m.id));
        unassigned = [...unassigned, ...page.filter((m) => m.status !== 'live' && !ids.has(m.id))];
        unassignedRows += page.length;
        unassignedMore = page.length === PAGE;
      }
    } catch (e) {
      toastError(e);
    } finally {
      loadingMore = false;
    }
  }

  // Core events come in bursts (a summary written, a job ended, several meetings changed): they
  // are coalesced into one reload.
  const RELOAD_DELAY_MS = 300;
  let reloadTimer: ReturnType<typeof setTimeout> | undefined;
  function scheduleReload() {
    clearTimeout(reloadTimer);
    reloadTimer = setTimeout(() => void load(), RELOAD_DELAY_MS);
  }

  // Question to the AI about this project's meetings only.
  let question = $state('');
  let answer = $state<Request | null>(null);
  // A question being sent: a second Enter or click before the core answers would queue it twice.
  let sending = $state(false);
  async function askProject() {
    const q = question.trim();
    if (!q || sending) return;
    sending = true;
    try {
      answer = await api.askHistory(q, id);
    } catch (e) {
      toastError(e);
    } finally {
      sending = false;
    }
  }

  async function refreshAnswer() {
    const rid = answer?.id;
    if (!rid) return;
    try {
      const r = (await api.recentRequests(200)).find((x) => x.id === rid);
      if (r && answer?.id === rid) answer = r;
    } catch {
      // The next event or reconnection updates it.
    }
  }

  onMount(() => {
    load();
    const uns = [
      onEvent('steno://meetings', scheduleReload),
      // A report of another project's meeting changes nothing here.
      onEvent('steno://report', (r) => {
        if (meetings.some((m) => m.id === r.meeting_id)) scheduleReload();
      }),
      onEvent('steno://request', (r) => {
        if (answer && r.id === answer.id) answer = r;
      }),
      // The answer may have arrived while the event stream was down.
      onResync(() => void refreshAnswer()),
    ];
    return () => {
      clearTimeout(reloadTimer);
      uns.forEach((u) => u());
    };
  });

  const planned = $derived(meetings.filter((m) => m.status === 'planned').sort(byStart));
  const groups = $derived.by(() => {
    void i18n.lang;
    return groupByDay(meetings.filter((m) => m.status !== 'planned'));
  });
  const openActions = $derived(actions.filter((a) => a.status === 'open'));
  // Standing decisions first; those a later meeting replaced after them.
  const sortedDecisions = $derived([...decisions.filter((d) => !d.replaced_in), ...decisions.filter((d) => d.replaced_in)]);
  async function restoreDecision(d: Decision) {
    try {
      await api.restoreDecision(d.id);
      d.replaced_in = null;
      d.replaced_by = null;
    } catch (e) {
      toastError(e);
    }
  }
  const shownActions = $derived(
    (actionStatus === 'all' ? actions : actions.filter((a) => a.status === actionStatus))
      .slice()
      .sort((a, b) => Number(isOverdue(b)) - Number(isOverdue(a))),
  );
  const templateName = (tid: string | null) => templates.find((x) => x.id === (tid ?? defaultTemplate))?.name ?? t('Standard');
  const listening = $derived(isListening(live.s) || live.s.state === 'processing');
  const overLimit = $derived(!!project && project.doc_chars > project.doc_limit);

  // Past meetings of the project: those loaded, or the project list's count while older pages are
  // not loaded yet.
  const pastCount = $derived.by(() => {
    const loaded = meetings.filter((m) => m.status !== 'planned').length;
    return meetingsMore ? Math.max(loaded, projects.list.find((p) => p.id === id)?.meeting_count ?? 0) : loaded;
  });
  const counts = $derived({
    meetings: pastCount ? String(pastCount) : '',
    reports: reports.length ? String(reports.length) : '',
    actions: openActions.length ? String(openActions.length) : '',
    decisions: decisions.length ? String(decisions.length) : '',
    extracts: extracts.length ? String(extracts.length) : '',
    context: '',
  } as Record<string, string>);

  // Guided preparation of the base context: a few questions whose answers are added to it.
  const GUIDE = [
    { key: 'goal', label: tk('Objectif'), question: tk('À quoi sert le projet ? Ce qui doit être livré, pour qui.'), placeholder: tk('Ex. Refondre l’export comptable de Brindille pour la clôture de mars.') },
    { key: 'people', label: tk('Interlocuteurs'), question: tk('Qui participe aux réunions, avec quel rôle ?'), placeholder: tk('Ex. Léa (cheffe de projet côté client), Malik (comptable), moi (dev).') },
    { key: 'dates', label: tk('Échéances'), question: tk('Quelles sont les dates clés ?'), placeholder: tk('Ex. Recette le 3 mars, mise en production le 12 mars.') },
    { key: 'vocab', label: tk('Vocabulaire'), question: tk('Sigles, noms de code, outils propres au projet ?'), placeholder: tk('Ex. « FEC » = fichier des écritures comptables ; ticket NOVA-12.') },
    { key: 'watch', label: tk('Points d’attention'), question: tk('Chiffres, règles ou risques à surveiller ?'), placeholder: tk('Ex. TVA belge à 21 % ; pas de livraison le vendredi.') },
  ] as const;
  let guideOpen = $state(false);
  let guide = $state<Record<string, string>>({});
  const showGuide = $derived(guideOpen || (!!project && !project.context.trim() && !contextText.trim()));
  const guideFilled = $derived(GUIDE.some((g) => guide[g.key]?.trim()));
  async function applyGuide() {
    const lines = GUIDE.filter((g) => guide[g.key]?.trim()).map((g) => `${t(g.label)} : ${guide[g.key].trim()}`);
    if (!lines.length) return;
    const before = contextText.trim();
    // Reset first: the questions may be opened again while the save is on its way.
    guide = {};
    guideOpen = false;
    contextText = (before ? `${before}\n\n` : '') + lines.join('\n');
    contextDirty = true;
    await save({ context: contextText });
  }

  // Saves are sent one at a time, each built on the previous answer: an older one can never
  // land after a newer one and undo it.
  let saveQueue: Promise<void> = Promise.resolve();
  function save(patch: { name?: string; context?: string; template?: string | null; language?: string | null } = {}): Promise<void> {
    clearTimeout(contextTimer);
    const run = saveQueue.then(() => saveNow(patch));
    saveQueue = run;
    return run;
  }

  async function saveNow(patch: { name?: string; context?: string; template?: string | null; language?: string | null }) {
    if (!project) return;
    const name = patch.name ?? project.name;
    const context = patch.context ?? contextText;
    const template = patch.template === undefined ? project.template : patch.template;
    const language = patch.language === undefined ? (project.language ?? null) : patch.language;
    if (name === project.name && context.trim() === project.context && template === project.template && language === (project.language ?? null)) {
      // Nothing to save: the text is the saved one again, reloads may refresh it.
      contextDirty = false;
      return;
    }
    try {
      project = await api.updateProject(id, name, context, template, language);
      // Text typed while the save was on its way stays (it is saved after the next pause).
      if (contextText.trim() === context.trim()) {
        // The field being typed in keeps its text as is (a trailing space, for instance).
        if (document.activeElement?.id !== `pctx-${id}`) contextText = project.context;
        contextDirty = false;
      }
      await loadProjects();
    } catch (e) {
      toastError(e);
    }
  }

  // Base context: saved once the user pauses typing, on leaving the field, and when the page
  // goes away (a shortcut or a route change can remove the field without a blur).
  let contextTimer: ReturnType<typeof setTimeout> | undefined;
  function contextInput() {
    contextDirty = true;
    clearTimeout(contextTimer);
    contextTimer = setTimeout(() => void save(), 1000);
  }
  onDestroy(() => {
    if (contextDirty) void save();
  });

  // Installed agents, read once the Settings tab is opened (detection runs the CLIs). Not keyed
  // on an empty list: with no installed agent the answer stays [] (issue #451). A failure lets
  // the next opening of the tab ask again.
  let agentsAsked = false;
  $effect(() => {
    if (tab !== 'settings' || agentsAsked) return;
    agentsAsked = true;
    api
      .detectAgents()
      .then((l) => (detectedAgents = l))
      .catch(() => (agentsAsked = false));
  });
  const emptyTier = (): AgentTier => ({ agent: '', model: '', effort: '' });
  const tiersOf = (a: AgentTiers | null | undefined): AgentTiers => ({
    search: { ...emptyTier(), ...a?.search },
    summary: { ...emptyTier(), ...a?.summary },
    quick: { ...emptyTier(), ...a?.quick },
  });
  const projectTiers = (): AgentTiers => tiersOf(project?.agent);
  function effortsOf(tier: AgentTier): string[] {
    return agentsList.find((a) => a.id === (tier.agent || defaultAgent))?.efforts ?? [];
  }
  function setTier(use: keyof AgentTiers, patch: Partial<AgentTier>) {
    const tiers = tiersOf(latest().agent);
    // Another agent: its model and effort start blank (those of the previous one do not apply).
    tiers[use] = patch.agent !== undefined ? { agent: patch.agent, model: '', effort: '' } : { ...tiers[use], ...patch };
    saveSettings({ agent: tiers });
  }

  function currentSettings(): ProjectSettings {
    return {
      agent: project?.agent ?? null,
      repoIds: project?.repo_ids ?? null,
      connectors: project?.connectors ?? null,
      correlation: project?.correlation ?? null,
      confidential: !!project?.confidential,
      retentionDays: project?.retention_days ?? null,
    };
  }

  // Changes are sent one at a time, in order, each built on the previous one: two saves in
  // flight could otherwise come back in another order and the older would undo the newer.
  let draft: ProjectSettings | null = null;
  let queue: Promise<void> = Promise.resolve();
  /** Settings as the user last set them (what is being saved), else as saved. */
  const latest = (): ProjectSettings => draft ?? currentSettings();

  async function saveSettings(patch: Partial<ProjectSettings>) {
    if (!project) return;
    if (patch.confidential && !latest().confidential) {
      const ok = await confirmDialog({
        title: t('Rendre le projet confidentiel ?'),
        message: t('Ses réunions deviennent confidentielles : aucun appel à une IA qui quitte l’ordinateur (ni corrélation, ni demande ; un compte rendu par l’IA locale seulement), et elles restent confidentielles si vous changez d’avis.'),
        confirm: t('Rendre confidentiel'),
      });
      if (!ok) return;
    }
    // A plain copy: the saved project is reactive state, which neither IPC nor the fake backend
    // should receive as is.
    const next: ProjectSettings = $state.snapshot({ ...latest(), ...patch });
    draft = next;
    saveSeq++;
    const run = queue.then(async () => {
      try {
        project = await api.setProjectSettings(id, next);
      } catch (e) {
        toastError(e);
      } finally {
        if (draft === next) draft = null;
      }
    });
    queue = run;
    await run;
    if (!draft) await loadProjects();
  }

  /**
   * Saves a change made with a checkbox or radio, then makes it show the settings again. Svelte
   * writes `checked` only when the saved value changes: after a cancelled confirmation or a failed
   * save, the box would keep the state the user clicked. `on` reads the box's state from settings.
   */
  async function saveCheck(e: Event, patch: Partial<ProjectSettings>, on: (s: ProjectSettings) => boolean) {
    const input = e.currentTarget as HTMLInputElement;
    await saveSettings(patch);
    const shown = on(latest());
    if (input.type === 'radio' && !shown) {
      // Each choice here is a pair: the other radio is the one to check again.
      const other = [...document.getElementsByName(input.name)].find((r) => r !== input);
      if (other instanceof HTMLInputElement) other.checked = true;
    } else {
      input.checked = shown;
    }
  }

  function toggleIn<T>(list: T[] | null | undefined, all: T[], item: T, on: boolean): T[] {
    const cur = list ?? all;
    return on ? [...new Set([...cur, item])] : cur.filter((x) => x !== item);
  }

  async function rename() {
    if (!project) return;
    const name = await promptDialog({ title: t('Renommer le projet'), value: project.name, placeholder: t('Nom du projet') });
    if (name === null || !name.trim()) return;
    await save({ name: name.trim() });
  }

  async function toggleArchived() {
    if (!project) return;
    const on = !project.archived;
    try {
      await api.setProjectArchived(id, on);
      await load();
      await loadProjects();
      toast(on ? t('Projet archivé : ses réunions le gardent, il n’est plus proposé.') : t('Projet désarchivé.'));
    } catch (e) {
      toastError(e);
    }
  }

  async function remove(withMeetings: boolean) {
    if (!project) return;
    const n = pastCount + planned.length;
    const ok = await confirmDialog(
      withMeetings
        ? {
            title: t('Supprimer le projet et ses réunions ?'),
            message: tn(n, '« {name} » et sa réunion (transcription, compte rendu, notes) seront supprimés définitivement.', '« {name} » et ses {n} réunions (transcriptions, comptes rendus, notes) seront supprimés définitivement.', { name: project.name }),
            confirm: t('Tout supprimer'),
            danger: true,
            typeToConfirm: project.name,
          }
        : {
            title: t('Supprimer ce projet ?'),
            message: n
              ? tn(n, 'Sa réunion reste dans Sténo, sans projet. Le contexte et les documents du projet sont supprimés.', 'Ses {n} réunions restent dans Sténo, sans projet. Le contexte et les documents du projet sont supprimés.')
              : t('Le contexte et les documents du projet sont supprimés.'),
            confirm: t('Supprimer le projet'),
            danger: true,
          },
    );
    if (!ok) return;
    try {
      await api.deleteProject(id, withMeetings);
      await loadProjects();
      toast(t('Projet supprimé.'));
      navigate('/projects');
    } catch (e) {
      toastError(e);
    }
  }

  async function exportTemplate() {
    if (!project) return;
    try {
      const toml = await api.exportProject(id);
      const file = `${slug(project.name, t('projet'))}.toml`;
      downloadText(file, toml, 'application/toml');
      toast(t('Modèle exporté : contexte, format, langue, corrélation et agent, sans dépôts, connecteurs ni documents.'));
    } catch (e) {
      toastError(e);
    }
  }

  // Merge into another project: chosen in the header, then confirmed.
  let mergeInto = $state<string | null>(null);
  const mergeTargets = $derived(projects.list.filter((p) => p.id !== id && !p.archived));
  async function merge() {
    const target = mergeTargets.find((p) => String(p.id) === mergeInto);
    if (!project || !target) return;
    const ok = await confirmDialog({
      title: t('Fusionner dans « {name} » ?', { name: target.name }),
      message: t('Les réunions de « {from} », leurs actions et décisions, ses documents et son contexte de base passent dans « {into} », qui garde ses réglages. « {from} » est ensuite supprimé.', { from: project.name, into: target.name }),
      confirm: t('Fusionner'),
    });
    if (!ok) return;
    try {
      await api.mergeProjects(id, target.id);
      await loadProjects();
      mergeInto = null;
      toast(t('Projets fusionnés.'));
      navigate(`/projects/${target.id}`);
    } catch (e) {
      toastError(e);
    }
  }

  async function unlinkSeries(s: string) {
    try {
      await api.unlinkCalendarSeries(s);
      await load();
    } catch (e) {
      toastError(e);
    }
  }

  async function exportMarkdown() {
    if (!project) return;
    try {
      const md = await api.exportProjectMarkdown(id);
      const file = `${slug(project.name, t('projet'))}.md`;
      downloadText(file, md, 'text/markdown');
    } catch (e) {
      toastError(e);
    }
  }

  const menuItems: MenuItem[] = $derived([
    { label: t('Renommer'), icon: 'pencil', action: rename },
    { label: project?.archived ? t('Désarchiver') : t('Archiver'), icon: 'download', action: toggleArchived },
    { label: t('Exporter en Markdown'), icon: 'download', action: exportMarkdown },
    ...(mergeTargets.length ? [{ label: t('Fusionner dans un autre projet…'), icon: 'swap', action: () => { mergeInto = ''; } }] : []),
    { label: t('Exporter comme modèle'), icon: 'share', action: exportTemplate },
    ...(project ? [projectShareItem(project)] : []),
    { label: t('Supprimer le projet'), icon: 'trash', action: () => remove(false), separatorBefore: true },
    { label: t('Supprimer le projet et ses réunions…'), icon: 'trash', action: () => remove(true) },
  ]);

  async function startHere() {
    try {
      await api.startMeeting(undefined, false, id);
      navigate('/live');
    } catch (e) {
      toastError(e);
    }
  }

  async function attach() {
    if (!attachId) return;
    try {
      await api.setMeetingProject(attachId, id);
      attachId = '';
      await load();
      await loadProjects();
    } catch (e) {
      toastError(e);
    }
  }

  async function detach(m: MeetingSummary) {
    try {
      await api.setMeetingProject(m.id, null);
      await load();
      await loadProjects();
    } catch (e) {
      toastError(e);
    }
  }

  // A project job is in progress while the core says so (it survives leaving the page), and
  // while the command that queues it has not answered yet. The core tells when it ends
  // (`steno://meetings`), success or failure: no timer.
  const inProgress = (job: ProjectJob | null | undefined) => job?.state === 'pending' || job?.state === 'running';
  async function startJob(queue: () => Promise<unknown>, setStarting: (on: boolean) => void): Promise<boolean> {
    setStarting(true);
    try {
      await queue();
      await load();
      return true;
    } catch (e) {
      toastError(e);
      return false;
    } finally {
      setStarting(false);
    }
  }

  const STATUS_FAILED = tk('Échec de la dernière mise à jour : {error}');
  const CHECK_FAILED = tk('Échec de la dernière vérification : {error}');

  // Project status written by the agent, rewritten after each new summary once asked for.
  let startingStatus = $state(false);
  const refreshing = $derived(startingStatus || inProgress(project?.status_job));
  async function refreshStatus() {
    await startJob(() => api.refreshProjectStatus(id), (on) => (startingStatus = on));
  }
  async function applyProposal() {
    const shown = project?.status?.context_proposal;
    if (!shown) return;
    try {
      project = await api.applyContextProposal(id, shown);
      contextText = project.context;
      toast(t('Contexte de base mis à jour.'));
    } catch (e) {
      toastError(e);
    }
  }
  async function dismissProposal() {
    try {
      await api.dismissContextProposal(id);
      if (project?.status) project.status.context_proposal = null;
    } catch (e) {
      toastError(e);
    }
  }

  // Check of the open actions by the agent (read-only): a suggestion per action, which the
  // user confirms (« Marquer faite ») or dismisses. Sténo never closes an action by itself.
  const CHECK_LABEL: Record<ActionCheck['status'], string> = {
    done: tk('Semble faite'),
    in_progress: tk('En cours'),
    not_started: tk('Pas commencée'),
    unknown: tk('Rien trouvé'),
  };
  let startingCheck = $state(false);
  const checking = $derived(startingCheck || inProgress(project?.check_job));
  async function checkActions() {
    if (await startJob(() => api.checkProjectActions(id), (on) => (startingCheck = on))) {
      toast(t('L’agent vérifie les actions en attente, en lecture seule. Ses propositions s’affichent ici.'));
    }
  }
  async function dismissCheck(a: Action) {
    try {
      await api.dismissActionCheck(a.id);
      a.check = undefined;
    } catch (e) {
      toastError(e);
    }
  }

  let actionList: HTMLUListElement | undefined = $state();
  let actionFilter: HTMLSelectElement | undefined = $state();
  let actionAnnouncement = $state('');

  async function toggleAction(a: Action, done: boolean) {
    const index = shownActions.indexOf(a);
    try {
      await api.setActionStatus(a.id, done ? 'done' : 'open');
      a.status = done ? 'done' : 'open';
      // Emptied first so that the same message twice is read twice.
      actionAnnouncement = '';
      await tick();
      actionAnnouncement = done ? t('Action marquée comme faite.') : t('Action rouverte.');
      // With a status filter the row leaves the list at once: the focus goes on to the next
      // action instead of falling back to the top of the window (issue #291).
      await refocusList(actionList, 'input.tick', index, actionFilter);
    } catch (e) {
      toastError(e);
    }
  }

  async function addFiles(list: FileList | null) {
    if (!list?.length || !project) return;
    for (const f of Array.from(list)) {
      uploading++;
      try {
        const added: ProjectFile = await api.addProjectFile(id, f);
        project.files.push(added);
        project.doc_chars += added.chars;
      } catch (e) {
        toastError(e);
      } finally {
        uploading--;
      }
    }
    if (fileInput) fileInput.value = '';
  }

  async function removeFile(f: ProjectFile) {
    if (!project) return;
    try {
      await api.deleteProjectFile(f.id);
      project.files = project.files.filter((x) => x.id !== f.id);
      project.doc_chars -= f.chars;
    } catch (e) {
      toastError(e);
    }
  }

  const size = (n: number) =>
    n < 1024 ? t('{n} o', { n }) : n < 1048576 ? t('{n} Ko', { n: Math.round(n / 1024) }) : t('{n} Mo', { n: (n / 1048576).toFixed(1) });

  function tabKey(e: KeyboardEvent) {
    const i = TABS.findIndex((x) => x.id === tab);
    let j = -1;
    if (e.key === 'ArrowRight') j = (i + 1) % TABS.length;
    else if (e.key === 'ArrowLeft') j = (i - 1 + TABS.length) % TABS.length;
    if (j < 0) return;
    e.preventDefault();
    setQuery({ tab: TABS[j].id });
    document.getElementById(`ptab-${TABS[j].id}`)?.focus();
  }
</script>

{#if error}
  <div class="empty full">
    <Icon name="warn" size={28} />
    <h2>{error}</h2>
    <a class="btn" href={href('/projects')}>{t('Retour à la liste')}</a>
  </div>
{:else if project}
  <div class="detail">
    <header class="dhead">
      <div class="row titlerow">
        <h1 class="grow">{project.name}</h1>
        <div class="row tools">
          {#if !project.archived}
            <button class="btn sm" onclick={startHere} disabled={listening} title={listening ? t('Une réunion est déjà en cours') : t('Démarrer l’écoute dans ce projet')}>
              <Icon name="play" size={12} stroke={2} />{t('Démarrer l’écoute')}
            </button>
          {/if}
          <Menu icon="dots" items={menuItems} title={t('Actions du projet')} />
        </div>
      </div>
      {#if mergeInto !== null}
        <div class="row mergebar">
          <select class="input" bind:value={mergeInto} aria-label={t('Projet dans lequel fusionner')}>
            <option value="" disabled>{t('Fusionner dans…')}</option>
            {#each mergeTargets as p (p.id)}<option value={String(p.id)}>{p.name}</option>{/each}
          </select>
          <button class="btn sm primary" onclick={merge} disabled={!mergeInto}>{t('Fusionner')}</button>
          <button class="btn sm ghost" onclick={() => (mergeInto = null)}>{t('Annuler')}</button>
        </div>
      {/if}
      <div class="row meta wrap">
        <span class="mi"><Icon name="meetings" size={13} />{tn(counts.meetings ? Number(counts.meetings) : 0, '{n} réunion', '{n} réunions')}</span>
        {#if openActions.length}<span class="mi"><Icon name="actions" size={13} />{tn(openActions.length, '{n} action en attente', '{n} actions en attente')}</span>{/if}
        <span class="mi"><Icon name="note" size={13} />{t('Format : {name}', { name: templateName(project.template) })}</span>
        {#if project.language}<span class="mi"><Icon name="mic" size={13} />{t('Langue : {name}', { name: languageName(project.language) })}</span>{/if}
        {#if project.archived}<span class="badge">{t('Archivé')}</span>{/if}
      </div>
      <div class="tabs" role="tablist" aria-label={t('Sections du projet')} tabindex="-1" onkeydown={tabKey}>
        {#each TABS as tb (tb.id)}
          <button id="ptab-{tb.id}" role="tab" aria-selected={tab === tb.id} aria-controls="ppanel" tabindex={tab === tb.id ? 0 : -1} onclick={() => setQuery({ tab: tb.id })}>
            {t(tb.label)}{#if counts[tb.id]}<span class="cnt">{counts[tb.id]}</span>{/if}
          </button>
        {/each}
      </div>
    </header>

    {#key tab}<div class="panel scroll" id="ppanel" role="tabpanel" aria-labelledby="ptab-{tab}">
      {#if tab === 'meetings'}
        {#if !project.archived && unassigned.length}
          <div class="row attach">
            <select class="input" bind:value={attachId} aria-label={t('Réunion à rattacher')}>
              <option value="">{t('Rattacher une réunion sans projet…')}</option>
              {#each unassigned as m (m.id)}<option value={m.id}>{m.title ?? t('Réunion sans titre')} — {shortDate(m.started_at)}</option>{/each}
            </select>
            <button class="btn sm" onclick={attach} disabled={!attachId}>{t('Rattacher')}</button>
            {#if unassignedMore}
              <button class="btn ghost sm" onclick={() => loadOlder('unassigned')} disabled={loadingMore}>{t('Proposer des réunions plus anciennes')}</button>
            {/if}
          </div>
        {/if}
        {#if planned.length}
          <h2 class="label day">{t('À venir')}</h2>
          {#each planned as m (m.id)}
            <div class="mrow">
              <a class="grow mlink" href={href(`/meetings/${m.id}`)}><span class="title ellipsis">{m.title ?? t('Réunion sans titre')}</span></a>
              <span class="when">{upcomingDay(m.started_at)} · {time(m.started_at)}</span>
            </div>
          {/each}
        {/if}
        {#each groups as g (g.day)}
          <h2 class="label day">{g.day}</h2>
          {#each g.items as m (m.id)}
            <div class="mrow">
              <a class="grow mlink" href={href(`/meetings/${m.id}`)}>
                <span class="title ellipsis">{m.title ?? t('Réunion sans titre')}</span>
                <span class="sub">
                  {time(m.started_at)} · {duration(m.started_at, m.ended_at)}
                  {#if m.open_actions}<span class="sep">·</span>{tn(m.open_actions, '{n} action', '{n} actions')}{/if}
                  {#if m.confidential}<span class="sep">·</span>{t('Confidentielle')}{/if}
                </span>
              </a>
              <button class="btn ghost sm icon" onclick={() => detach(m)} title={t('Retirer du projet')} aria-label={t('Retirer « {title} » du projet', { title: m.title ?? t('Sans titre') })}><Icon name="x" size={13} /></button>
            </div>
          {/each}
        {/each}
        {#if meetingsMore}
          <button class="btn ghost sm older" onclick={() => loadOlder('project')} disabled={loadingMore}>{t('Afficher les réunions plus anciennes')}</button>
        {/if}
        {#if !meetings.length}
          <div class="empty"><Icon name="meetings" size={24} stroke={1.5} /><p>{t('Aucune réunion dans ce projet.')}</p>
            <p class="small faint">{t('Choisissez le projet en démarrant l’écoute, ou depuis la page d’une réunion.')}</p></div>
        {/if}
      {:else if tab === 'status'}
        {#if !project.confidential}
          <form class="row ask" onsubmit={(e) => { e.preventDefault(); askProject(); }}>
            <AgentGate block align="start">
              {#snippet children(off)}
                <input class="input grow" bind:value={question} disabled={off} placeholder={t('Ex. Qu’a-t-on décidé pour l’export ?')} aria-label={t('Question sur ce projet')} />
                <button class="btn" type="submit" disabled={off || !question.trim() || sending}><Icon name="ask" size={14} />{t('Demander à l’IA')}</button>
              {/snippet}
            </AgentGate>
          </form>
          {#if answer}
            <section class="answer" aria-label={t('Réponse sur le projet')}>
              <div class="row"><span class="label grow">{t('Réponse de l’IA, d’après les réunions du projet')}</span><button class="btn ghost sm icon" onclick={() => (answer = null)} aria-label={t('Fermer la réponse')}><Icon name="x" size={13} /></button></div>
              <RequestCard req={answer} />
            </section>
          {/if}
        {/if}
        <article class="rcard">
          <h2 class="bhead"><Icon name="calendar" size={14} />{t('Avant la prochaine réunion')}</h2>
          <ProjectBrief projectId={id} />
        </article>
        {#if project.status}
          <div class="row filters">
            <span class="small faint grow">{t('Mis à jour {when}', { when: relDay(project.status.updated_at).toLowerCase() })}{#if project.status.stale} · <span class="pill-stale">{t('Nouveau compte rendu depuis')}</span>{/if}</span>
            {#if !project.confidential}
              <AgentGate align="end">
                {#snippet children(off)}
                  <button class="btn sm" onclick={refreshStatus} disabled={off || refreshing}><Icon name="refresh" size={13} />{refreshing ? t('Mise à jour…') : t('Mettre à jour')}</button>
                {/snippet}
              </AgentGate>
            {/if}
          </div>
          {@render jobNote(project.status_job, STATUS_FAILED)}
          {@render proposal()}
          <article class="rcard" aria-label={t('État du projet')}>
            <Markdown source={project.status.markdown} compact />
          </article>
          <p class="small faint">{t('Rédigé par l’agent à partir des comptes rendus, actions et décisions du projet ; mis à jour après chaque nouveau compte rendu.')}</p>
        {:else}
          <div class="empty">
            <Icon name="note" size={24} stroke={1.5} />
            <p>{t('Pas encore d’état du projet.')}</p>
            <p class="small faint">{t('L’agent résume où en est le projet à partir de ses comptes rendus, actions et décisions, puis le tient à jour après chaque nouveau compte rendu. Il peut aussi proposer de compléter le contexte de base.')}</p>
            {#if project.confidential}
              <p class="small faint">{t('Projet confidentiel : aucun appel à une IA qui quitte l’ordinateur.')}</p>
            {:else if reports.length}
              <AgentGate>
                {#snippet children(off)}
                  <button class="btn sm primary" onclick={refreshStatus} disabled={off || refreshing}><Icon name="agent" size={13} />{refreshing ? t('Rédaction…') : t('Rédiger l’état du projet')}</button>
                {/snippet}
              </AgentGate>
              {@render jobNote(project.status_job, STATUS_FAILED)}
            {:else}
              <p class="small faint">{t('Il faut au moins un compte rendu dans le projet.')}</p>
            {/if}
          </div>
        {/if}
      {:else if tab === 'reports'}
        {#each reports as r (r.meeting_id)}
          <article class="rcard">
            <header class="row">
              <a class="grow rtitle" href={href(`/meetings/${r.meeting_id}`)}>{r.title ?? t('Réunion sans titre')}</a>
              <span class="when">{dayLabel(r.started_at)}{#if r.version > 1} · v{r.version}{/if}</span>
            </header>
            <Markdown source={r.markdown} compact />
          </article>
        {:else}
          <div class="empty"><Icon name="note" size={24} stroke={1.5} /><p>{t('Aucun compte rendu pour l’instant.')}</p></div>
        {/each}
      {:else if tab === 'actions'}
        <div class="row filters">
          <select class="input" bind:value={actionStatus} bind:this={actionFilter} aria-label={t('Statut')}>
            <option value="open">{t('À faire')}</option>
            <option value="done">{t('Faites')}</option>
            <option value="all">{t('Toutes')}</option>
          </select>
          <span class="grow"></span>
          {#if openActions.length}
            <AgentGate align="end">
              {#snippet children(off)}
                <button class="btn sm" onclick={checkActions} disabled={off || checking} title={off ? undefined : t('L’agent cherche dans les dépôts et connecteurs du projet si chaque action est faite. Il ne modifie rien.')}>
                  <Icon name="search" size={13} />{checking ? t('Vérification…') : t('Vérifier avec l’agent')}
                </button>
              {/snippet}
            </AgentGate>
          {/if}
        </div>
        {#if openActions.length}{@render jobNote(project.check_job, CHECK_FAILED)}{/if}
        <p class="sr-only" role="status">{actionAnnouncement}</p>
        {#if shownActions.length}
          <ul class="list" bind:this={actionList}>
            {#each shownActions as a (a.id)}
              <li class:done={a.status === 'done'}>
                <input class="tick" type="checkbox" checked={a.status === 'done'} onchange={(e) => toggleAction(a, e.currentTarget.checked)} aria-label={t('Fait : {text}', { text: a.text })} />
                <div class="grow">
                  <p class="txt">{a.text}</p>
                  <p class="sub small"><a href={href(`/meetings/${a.meeting_id}`)}><Icon name="meetings" size={12} />{a.meeting_title ?? t('Réunion')}</a>{#if a.meeting_started_at}<span class="sep">·</span>{dayLabel(a.meeting_started_at)}{/if}</p>
                  {#if a.check && a.status === 'open'}
                    <div class="check {a.check.status}" role="group" aria-label={t('Vérification de l’agent')}>
                      <span class="cbadge">{t(CHECK_LABEL[a.check.status])}</span>
                      <span class="evidence">{a.check.evidence || t('Pas de preuve donnée.')}</span>
                      <span class="cacts">
                        {#if a.check.url}<button class="btn ghost sm" onclick={() => openExternal(a.check!.url!)} title={a.check.url}><Icon name="external" size={11} />{t('Voir')}</button>{/if}
                        {#if a.check.status === 'done'}<button class="btn sm" onclick={() => toggleAction(a, true)}><Icon name="check" size={11} />{t('Marquer faite')}</button>{/if}
                        <button class="btn ghost sm" onclick={() => dismissCheck(a)} aria-label={t('Écarter la vérification de « {text} »', { text: a.text })}>{t('Écarter')}</button>
                      </span>
                    </div>
                  {/if}
                </div>
                <span class="owner">{#if a.owner}<span class="avatar xs" style="--c: {speakerColor(a.owner)}" aria-hidden="true">{initial(ownerName(a))}</span>{/if}{ownerName(a)}</span>
                <span class="due" class:late={isOverdue(a)} class:none={!a.due}>{#if isOverdue(a)}<Icon name="warn" size={11} /><span class="sr-only">{t('En retard :')}</span>{/if}{a.due ? shortDate(a.due) : ''}</span>
              </li>
            {/each}
          </ul>
        {:else}
          <div class="empty"><Icon name="check" size={24} stroke={1.5} /><p>{actionStatus === 'open' ? t('Aucune action en attente.') : t('Aucune action.')}</p></div>
        {/if}
      {:else if tab === 'decisions'}
        {#if decisions.length}
          <ul class="list">
            {#each sortedDecisions as d (d.id)}
              <li class:replaced={!!d.replaced_in}>
                <span class="bullet" aria-hidden="true"><Icon name={d.replaced_in ? 'swap' : 'check'} size={11} stroke={2.2} /></span>
                <div class="grow">
                  <p class="txt">{d.text}</p>
                  <p class="sub small"><a href={href(`/meetings/${d.meeting_id}`)}><Icon name="meetings" size={12} />{meetings.find((m) => m.id === d.meeting_id)?.title ?? t('Réunion')}</a><span class="sep">·</span>{dayLabel(d.created_at)}</p>
                  {#if d.replaced_in}
                    <p class="repl small">
                      <span>{t('Remplacée par : {text}', { text: d.replaced_by ?? '' })}</span>
                      <a href={href(`/meetings/${d.replaced_in}`)}>{meetings.find((m) => m.id === d.replaced_in)?.title ?? t('Réunion')}</a>
                      <button class="btn ghost sm" onclick={() => restoreDecision(d)} aria-label={t('« {text} » est toujours valable', { text: d.text })}>{t('Toujours valable')}</button>
                    </p>
                  {/if}
                </div>
              </li>
            {/each}
          </ul>
        {:else}
          <div class="empty"><Icon name="actions" size={24} stroke={1.5} /><p>{t('Aucune décision pour l’instant.')}</p></div>
        {/if}
      {:else if tab === 'extracts'}
        {#if extracts.length}
          <ExtractList {extracts} showMeeting audioOf={(mid) => extractAudio[mid] ?? null} onchanged={load} />
        {:else}
          <div class="empty"><Icon name="flag" size={24} stroke={1.5} /><p>{t('Aucun extrait dans ce projet.')}</p>
            <p class="small faint">{t('Dans la transcription d’une réunion, « Choisir un passage » garde des phrases comme extrait ; un moment marqué aussi, depuis les notes.')}</p></div>
        {/if}
      {:else if tab === 'settings'}
        <div class="ctx">
          <p class="faint small">{t('Ces réglages restreignent ceux de Sténo pour les réunions du projet : ils n’ajoutent jamais un dépôt, un connecteur ni une durée de conservation.')}</p>

          <span class="lbl">{t('Dossiers lisibles')}</span>
          <label class="check small"><input type="radio" name="prepos-{id}" checked={project.repo_ids == null} onchange={(e) => saveCheck(e, { repoIds: null }, (s) => s.repoIds == null)} /> {t('Tous ceux cochés dans les réglages')}</label>
          <label class="check small"><input type="radio" name="prepos-{id}" checked={project.repo_ids != null} onchange={(e) => saveCheck(e, { repoIds: repos.map((r) => r.id) }, (s) => s.repoIds != null)} /> {t('Seulement ceux-ci :')}</label>
          {#if project.repo_ids != null}
            <div class="picks">
              {#each repos as r (r.id)}
                <label class="check small"><input type="checkbox" checked={project.repo_ids.includes(r.id)} onchange={(e) => saveCheck(e, { repoIds: toggleIn(latest().repoIds, repos.map((x) => x.id), r.id, e.currentTarget.checked) }, (s) => !!s.repoIds?.includes(r.id))} /> {r.label || r.path}</label>
              {:else}
                <p class="faint small">{t('Aucun dépôt coché dans les réglages.')}</p>
              {/each}
            </div>
          {/if}

          <span class="lbl">{t('Connecteurs')}</span>
          <label class="check small"><input type="radio" name="pconn-{id}" checked={project.connectors == null} onchange={(e) => saveCheck(e, { connectors: null }, (s) => s.connectors == null)} /> {t('Tous ceux cochés dans les réglages')}</label>
          <label class="check small"><input type="radio" name="pconn-{id}" checked={project.connectors != null} onchange={(e) => saveCheck(e, { connectors: connectors.map((c) => c.name) }, (s) => s.connectors != null)} /> {t('Seulement ceux-ci :')}</label>
          {#if project.connectors != null}
            <div class="picks">
              {#each connectors as c (c.id)}
                <label class="check small"><input type="checkbox" checked={project.connectors.includes(c.name)} onchange={(e) => saveCheck(e, { connectors: toggleIn(latest().connectors, connectors.map((x) => x.name), c.name, e.currentTarget.checked) }, (s) => !!s.connectors?.includes(c.name))} /> {c.name}</label>
              {:else}
                <p class="faint small">{t('Aucun connecteur coché dans les réglages.')}</p>
              {/each}
            </div>
          {/if}

          <span class="lbl">{t('Agent IA')}</span>
          <p class="faint small">{t('Par usage, pour les réunions du projet. Vide : comme les réglages. Un connecteur reste désactivé si l’agent choisi ne sait pas bloquer ses outils d’écriture.')}</p>
          <div class="tiers">
            {#each USES as u (u.id)}
              {@const tier = projectTiers()[u.id]}
              <span class="small">{t(u.label)}</span>
              <select class="input" value={tier.agent} onchange={(e) => setTier(u.id, { agent: e.currentTarget.value })} aria-label={t('Agent : {use}', { use: t(u.label) })}>
                <option value="">{t('Comme les réglages')}</option>
                {#each agentsList as a (a.id)}<option value={a.id}>{agentName(a.id, agentsList)}</option>{/each}
                {#if tier.agent && !agentsList.some((a) => a.id === tier.agent)}<option value={tier.agent}>{tier.agent}</option>{/if}
              </select>
              <input class="input" value={tier.model} placeholder={t('Modèle (comme les réglages)')} onchange={(e) => setTier(u.id, { model: e.currentTarget.value.trim() })} aria-label={t('Modèle : {use}', { use: t(u.label) })} />
              <select class="input" value={tier.effort} onchange={(e) => setTier(u.id, { effort: e.currentTarget.value })} aria-label={t('Réflexion : {use}', { use: t(u.label) })} disabled={!effortsOf(tier).length && !tier.effort}>
                <option value="">{t('Réflexion (comme les réglages)')}</option>
                {#each effortsOf(tier) as ef (ef)}<option value={ef}>{ef}</option>{/each}
                {#if tier.effort && !effortsOf(tier).includes(tier.effort)}<option value={tier.effort}>{tier.effort}</option>{/if}
              </select>
              <div class="twarn"><DiskReadWarning agent={tier.agent} agents={detectedAgents} /></div>
            {/each}
          </div>

          <label class="lbl" for="pcorr-{id}">{t('Corrélation')}</label>
          <select id="pcorr-{id}" class="input tpl" value={project.correlation ?? ''} onchange={(e) => saveSettings({ correlation: (e.currentTarget.value || null) as ProjectSettings['correlation'] })}>
            <option value="">{t('Comme la réunion (réglages au démarrage)')}</option>
            <option value="off">{t('Désactivée')}</option>
            <option value="on_demand">{t('À la demande')}</option>
            <option value="auto">{t('Automatique')}</option>
          </select>

          <label class="lbl" for="pret-{id}">{t('Conservation des transcriptions')}</label>
          <select id="pret-{id}" class="input tpl" value={project.retention_days ? String(project.retention_days) : ''} onchange={(e) => saveSettings({ retentionDays: e.currentTarget.value ? Number(e.currentTarget.value) : null })}>
            <option value="">{globalRetention ? t('Comme les réglages ({n} jours)', { n: globalRetention }) : t('Comme les réglages (sans limite)')}</option>
            {#each retentionChoices as d (d)}<option value={String(d)}>{globalRetention && d > globalRetention ? t('{n} jours (limite des réglages : {m} jours)', { n: d, m: globalRetention }) : t('{n} jours', { n: d })}</option>{/each}
          </select>

          <span class="lbl">{t('Séries du calendrier')}</span>
          {#if project.series?.length}
            <ul class="files">
              {#each project.series as s (s.series)}
                <li>
                  <Icon name="refresh" size={14} />
                  <span class="grow ellipsis">{s.title || s.series}</span>
                  <button class="btn ghost sm icon" onclick={() => unlinkSeries(s.series)} title={t('Détacher cette série')} aria-label={t('Détacher la série « {title} » du projet', { title: s.title || s.series })}><Icon name="x" size={13} /></button>
                </li>
              {/each}
            </ul>
          {:else}
            <p class="faint small">{t('Aucune. Depuis une réunion issue d’un événement récurrent du calendrier, « Rattacher toute la série » y fait entrer toutes ses occurrences.')}</p>
          {/if}

          <label class="check conf"><input type="checkbox" checked={!!project.confidential} onchange={(e) => saveCheck(e, { confidential: e.currentTarget.checked }, (s) => s.confidential)} /> {t('Projet confidentiel')}</label>
          <p class="faint small">{project.confidential ? t('Les réunions du projet sont confidentielles : aucun appel à une IA qui quitte l’ordinateur (un compte rendu par l’IA locale seulement). Si vous décochez, celles qui existent le restent.') : t('Aucun appel à une IA qui quitte l’ordinateur pour les réunions du projet (un compte rendu par l’IA locale seulement), et elles sont exclues des questions sur l’historique et de steno mcp.')}</p>
        </div>
      {:else}
        {@render proposal()}
        <div class="ctx">
          {#if showGuide}
            <section class="guide" aria-label={t('Questions pour démarrer')}>
              <p class="ptitle"><Icon name="note" size={13} />{t('Préparer le contexte de base')}</p>
              <p class="small faint">{t('Quelques questions pour bien démarrer : l’IA s’en sert pour chaque compte rendu du projet. Répondez à celles qui comptent, laissez les autres vides.')}</p>
              {#each GUIDE as g (g.key)}
                <label class="gq">
                  <span class="small">{t(g.question)}</span>
                  <textarea class="input" rows="2" bind:value={guide[g.key]} placeholder={t(g.placeholder)} aria-label={t(g.label)}></textarea>
                </label>
              {/each}
              <div class="row pacts">
                <button class="btn sm primary" onclick={applyGuide} disabled={!guideFilled}>{t('Ajouter au contexte')}</button>
                {#if guideOpen}<button class="btn sm ghost" onclick={() => { guideOpen = false; guide = {}; }}>{t('Annuler')}</button>{/if}
              </div>
            </section>
          {/if}
          <div class="row docs-h">
            <label class="lbl" for="pctx-{id}">{t('Contexte de base')}</label>
            {#if !showGuide}<button class="btn ghost sm" onclick={() => (guideOpen = true)}><Icon name="plus" size={12} />{t('Compléter avec les questions')}</button>{/if}
          </div>
          <p class="faint small">{t('Repris pour chaque réunion du projet. Le contexte d’une réunion l’emporte en cas de contradiction.')}</p>
          <textarea
            id="pctx-{id}"
            class="input"
            rows="6"
            bind:value={contextText}
            oninput={contextInput}
            onblur={() => save()}
            placeholder={t('Objectif, vocabulaire, chiffres et règles à surveiller… Ex. « Refonte Nova : mise en production fin mars, TVA belge à 21 % ».')}
          ></textarea>

          <div class="row docs-h">
            <span class="lbl">{t('Documents de référence')}</span>
            <span class="faint small">{t('Lus par l’IA pour chaque compte rendu du projet.')}</span>
          </div>
          {#if project.files.length}
            <ul class="files">
              {#each project.files as f (f.id)}
                <li>
                  <Icon name="file" size={14} />
                  <span class="grow ellipsis" title={f.name}>{f.name}</span>
                  <span class="badge outline">{KIND_LABEL[f.kind] ? t(KIND_LABEL[f.kind]) : f.kind}</span>
                  <span class="faint small tnum">{size(f.size)}</span>
                  {#if f.truncated}<span class="badge warn" title={t('Document long : seul le début est lu par l’IA')}>{t('extrait')}</span>{/if}
                  <button class="btn ghost sm icon" onclick={() => removeFile(f)} title={t('Retirer ce document')} aria-label={t('Retirer {name}', { name: f.name })}><Icon name="x" size={13} /></button>
                </li>
              {/each}
            </ul>
          {/if}
          {#if overLimit}
            <p class="warnline small" role="status"><Icon name="warn" size={13} />{t('Les documents dépassent ce que l’IA lit pour chaque compte rendu : les derniers seront laissés de côté. Retirez ceux qui ne servent plus.')}</p>
          {/if}
          <div class="row">
            <button class="btn sm" onclick={() => fileInput?.click()} disabled={uploading > 0}>
              {#if uploading}<span class="spin" aria-hidden="true"></span>{t('Lecture…')}{:else}<Icon name="paperclip" size={14} />{t('Ajouter des documents')}{/if}
            </button>
            <input bind:this={fileInput} type="file" multiple accept={ACCEPT} hidden onchange={(e) => addFiles(e.currentTarget.files)} />
          </div>

          <label class="lbl" for="ptpl-{id}">{t('Format du compte rendu')}</label>
          <select id="ptpl-{id}" class="input tpl" value={project.template ?? ''} onchange={(e) => save({ template: e.currentTarget.value || null })}>
            <option value="">{t('Par défaut ({name})', { name: templateName(null) })}</option>
            <optgroup label={t('Formats prédéfinis')}>
              {#each templates.filter((x) => x.builtin) as tpl (tpl.id)}<option value={tpl.id}>{tpl.name}</option>{/each}
            </optgroup>
            {#if templates.some((x) => !x.builtin)}
              <optgroup label={t('Mes formats')}>
                {#each templates.filter((x) => !x.builtin) as tpl (tpl.id)}<option value={tpl.id}>{tpl.name}</option>{/each}
              </optgroup>
            {/if}
          </select>
          <p class="faint small">{t('Utilisé pour les réunions du projet qui n’ont pas de format choisi.')}</p>

          <label class="lbl" for="plang-{id}">{t('Langue des réunions')}</label>
          <select id="plang-{id}" class="input tpl" value={project.language ?? ''} onchange={(e) => save({ language: e.currentTarget.value || null })}>
            <option value="">{t('Celle des réglages')}</option>
            {#each SPOKEN_LANGUAGES as [code, label] (code)}<option value={code}>{t(label)}</option>{/each}
            {#if unlistedLanguage(project.language, SPOKEN_LANGUAGES)}<option value={project.language}>{languageName(project.language!)}</option>{/if}
          </select>
          <p class="faint small">{t('Transcription en direct, retranscription de fin de réunion et compte rendu. S’applique aussi aux comptes rendus régénérés.')}</p>
          {#if cannotRetranscribe(project.language, isLinux || isWindows)}<p class="faint small">{isWindows ? t('Sous Windows, la retranscription de fin de réunion ne se fait qu’en français, anglais, espagnol ou allemand : dans cette langue, la réunion garde la transcription du direct.') : t('Sous Linux, la retranscription de fin de réunion ne se fait qu’en français, anglais, espagnol ou allemand : dans cette langue, la réunion garde la transcription du direct.')}</p>{/if}
        </div>
      {/if}
    </div>{/key}
  </div>
{/if}

<!-- Why the project's last job failed, or why it waits: shown on the page, not only in a
     notification that goes away (or never shows). -->
{#snippet jobNote(job: ProjectJob | null | undefined, failed: string)}
  {#if job?.state === 'error'}
    <p class="jobnote err small" role="status"><Icon name="warn" size={13} />{t(failed, { error: job.error ?? '' })}</p>
  {:else if job?.state === 'pending' && job.error}
    <p class="jobnote small faint" role="status"><Icon name="clock" size={13} />{t('En attente : {error}', { error: job.error })}</p>
  {/if}
{/snippet}

{#snippet proposal()}
  {#if project?.status?.context_proposal}
    <section class="proposal" aria-label={t('Mise à jour du contexte de base proposée')}>
      <p class="ptitle"><Icon name="agent" size={13} />{t('L’agent propose de mettre à jour le contexte de base')}</p>
      <p class="ptext">{project.status.context_proposal}</p>
      <div class="row pacts">
        <button class="btn sm primary" onclick={applyProposal}>{t('Remplacer le contexte')}</button>
        <button class="btn sm ghost" onclick={dismissProposal}>{t('Écarter')}</button>
      </div>
    </section>
  {/if}
{/snippet}

<style>
  .detail { display: flex; flex-direction: column; height: 100%; min-height: 0; }
  .dhead { padding: 24px 32px 0; border-bottom: 1px solid var(--line); flex: none; }
  .titlerow { align-items: flex-start; gap: 12px; }
  .tools { gap: 4px; color: var(--text-2); }
  .meta { gap: 6px 14px; margin-top: 8px; color: var(--text-2); font-size: 12.5px; }
  .mi { display: inline-flex; align-items: center; gap: 6px; }
  .mi :global(.icon) { color: var(--text-3); }
  .tabs { display: flex; gap: 4px; margin-top: 18px; margin-left: -10px; }
  .tabs button { position: relative; border: 0; background: none; height: 36px; padding: 0 10px 2px; font: inherit; font-weight: 500; color: var(--text-2); display: inline-flex; align-items: center; gap: 6px; }
  .tabs button:hover { color: var(--text); }
  .tabs button[aria-selected='true'] { color: var(--text); box-shadow: inset 0 -2px 0 var(--accent); }
  .cnt { min-width: 18px; height: 17px; padding: 0 5px; border-radius: var(--r-pill); background: var(--surface-2); font-size: var(--fs-micro); color: var(--text-2); font-weight: 600; display: inline-grid; place-items: center; }
  .tabs button[aria-selected='true'] .cnt { background: var(--accent-soft); color: var(--accent-text); }
  .panel { flex: 1; min-height: 0; padding: 20px 32px 48px; animation: appear var(--t) var(--ease); }
  .day { padding: 14px 0 6px; }
  .attach { gap: 8px; margin-bottom: 8px; flex-wrap: wrap; }
  .older { display: flex; margin: 10px auto 0; }
  .attach .input { max-width: 420px; height: 30px; font-size: 12.5px; }
  .mrow { display: flex; align-items: center; gap: 8px; padding: 8px 10px; border-radius: 10px; }
  .mrow:hover { background: var(--hover); }
  .mlink { display: flex; flex-direction: column; min-width: 0; text-decoration: none; color: inherit; }
  .title { font-weight: 600; font-size: 13.5px; }
  .sub { color: var(--text-3); font-size: var(--fs-meta); margin-top: 2px; display: flex; align-items: center; flex-wrap: wrap; }
  .sub a { color: var(--text-2); text-decoration: none; display: inline-flex; align-items: center; gap: 5px; }
  .sep { margin: 0 6px; }
  .when { font-size: var(--fs-meta); color: var(--text-3); white-space: nowrap; }
  .rcard { padding: 16px 18px; margin-bottom: 14px; border: 1px solid var(--line); border-radius: var(--radius-lg); background: var(--surface); box-shadow: var(--shadow-sm); }
  .rcard header { gap: 10px; margin-bottom: 8px; align-items: baseline; }
  .rtitle { font-weight: 600; color: var(--text); text-decoration: none; }
  .rtitle:hover { color: var(--accent-text); }
  .filters { margin-bottom: 12px; gap: 8px; align-items: center; }
  .check { margin-top: 8px; padding: 8px 10px; border-radius: 8px; background: var(--surface-2); box-shadow: inset 0 0 0 1px var(--line); display: flex; flex-wrap: wrap; align-items: center; gap: 6px 8px; font-size: var(--fs-meta); }
  .check.done { background: var(--accent-soft); box-shadow: none; }
  .cbadge { font-weight: 600; color: var(--text-2); }
  .check.done .cbadge { color: var(--accent-text); }
  .evidence { color: var(--text-2); flex: 1 1 220px; min-width: 0; overflow-wrap: anywhere; }
  .cacts { display: inline-flex; gap: 4px; margin-left: auto; }
  .filters .input { width: auto; height: 30px; font-size: 12.5px; }
  .jobnote { display: flex; align-items: center; gap: 6px; margin: 0 0 12px; }
  .jobnote.err { color: var(--err); }
  .list { list-style: none; margin: 0; padding: 4px 0; background: var(--surface); border: 1px solid var(--line); border-radius: var(--radius-lg); box-shadow: var(--shadow-sm); overflow: hidden; }
  .list li { display: flex; align-items: flex-start; gap: 14px; padding: 12px 16px; border-top: 1px solid var(--line); }
  .list li:first-child { border-top: 0; }
  .txt { font-size: var(--fs-body); line-height: 1.45; }
  li.done .txt { color: var(--text-3); text-decoration: line-through; }
  .owner { display: inline-flex; align-items: center; gap: 7px; min-width: 100px; justify-content: flex-end; color: var(--text-2); font-size: 12.5px; }
  .avatar.xs { width: 20px; height: 20px; font-size: 10px; }
  .due { min-width: 64px; height: 22px; display: inline-grid; place-items: center; padding: 0 8px; border-radius: var(--r-pill); background: var(--surface-2); color: var(--text-2); font-size: var(--fs-meta); }
  .due.none { background: transparent; }
  .due.late { display: inline-flex; align-items: center; justify-content: center; gap: 3px; background: var(--warn-soft); color: var(--warn-text); font-weight: 600; }
  .bullet { width: 20px; height: 20px; border-radius: 50%; display: grid; place-items: center; background: var(--ok-soft); color: var(--ok); flex: none; margin-top: 1px; }
  .ctx { display: flex; flex-direction: column; gap: 8px; max-width: 720px; }
  .lbl { font-weight: 600; font-size: var(--fs-ui); margin-top: 6px; }
  .ctx > .lbl:first-child { margin-top: 0; }
  textarea { resize: vertical; min-height: 96px; line-height: 1.5; font: inherit; }
  .docs-h { gap: 8px; align-items: baseline; flex-wrap: wrap; margin-top: 10px; }
  .docs-h .lbl { margin-top: 0; }
  .files { list-style: none; margin: 0; padding: 0; border: 1px solid var(--line); border-radius: var(--radius-lg, 10px); background: var(--surface); }
  .files li { display: flex; align-items: center; gap: 8px; padding: 6px 8px 6px 10px; border-top: 1px solid var(--line); color: var(--text-2); }
  .files li:first-child { border-top: 0; }
  .files li .grow { color: var(--text); }
  .warnline { display: flex; align-items: center; gap: 6px; color: var(--warn); }
  .tpl { max-width: 360px; }
  .picks { display: flex; flex-direction: column; gap: 4px; padding-left: 22px; }
  .tiers { display: grid; grid-template-columns: max-content 1fr 1fr 1fr; gap: 6px 8px; align-items: center; }
  .tiers .input { height: 30px; font-size: 12.5px; min-width: 0; }
  .twarn { grid-column: 1 / -1; }
  .twarn:not(:has(p)) { position: absolute; }
  .spin { width: 12px; height: 12px; border: 1.5px solid currentColor; border-right-color: transparent; border-radius: 50%; animation: spin 0.8s linear infinite; }
  @keyframes spin { to { transform: rotate(360deg); } }
  .empty.full { height: 100%; }
  li.replaced .txt { color: var(--text-3); text-decoration: line-through; }
  li.replaced .bullet { background: var(--surface-2); color: var(--text-3); }
  .repl { margin-top: 6px; display: flex; flex-wrap: wrap; align-items: center; gap: 4px 8px; color: var(--text-2); }
  .repl a { color: var(--text-2); }
  .mergebar { gap: 8px; margin-top: 10px; }
  .mergebar .input { width: auto; height: 30px; font-size: 12.5px; }
  .ask { gap: 8px; margin-bottom: 12px; }
  .answer { margin-bottom: 14px; display: flex; flex-direction: column; gap: 6px; }
  .bhead { display: flex; align-items: center; gap: 8px; font-size: var(--fs-h3); margin-bottom: 6px; }
  .guide { margin-bottom: 16px; padding: 12px 14px; border-radius: var(--radius-lg); border: 1px dashed var(--line-strong); display: flex; flex-direction: column; gap: 8px; }
  .gq { display: flex; flex-direction: column; gap: 4px; }
  .proposal { margin-bottom: 14px; padding: 12px 14px; border-radius: var(--radius-lg); background: var(--accent-soft); display: flex; flex-direction: column; gap: 8px; }
  .ptitle { display: inline-flex; align-items: center; gap: 6px; font-weight: 600; color: var(--accent-text); font-size: 13px; }
  .ptext { white-space: pre-wrap; font-size: var(--fs-body); line-height: 1.45; }
  .pacts { gap: 6px; }
  .pill-stale { color: var(--accent-text); font-weight: 600; }

  /* Narrow window (text zoomed in): the tabs go on two lines instead of out of the window. */
  @media (max-width: 680px) {
    .tabs { flex-wrap: wrap; }
  }
</style>
