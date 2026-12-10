<script lang="ts">
  import AgentGate from '../../lib/components/AgentGate.svelte';
  import { api, openExternal } from '../../lib/api';
  import type { MeetingDetail, Report } from '../../lib/types';
  import { time, shortDate } from '../../lib/format';
  import { copyText, slug, toast, toastError } from '../../lib/ui.svelte';
  import { copyRich, plainText, printDocument, reportHtml, saveExport, type ExportFormat } from '../../lib/exporting';
  import { stenoShareItem } from '../../lib/stenoFiles.svelte';
  import Menu, { type MenuItem } from '../../lib/components/Menu.svelte';
  import { initial, speakerColor, speakerName } from '../../lib/components/speakers';
  import { isEmptyBody, notesMarkdown, splitReport } from '../../lib/report';
  import { reportLang } from '../../lib/contentLang.svelte';
  import Markdown from '../../lib/components/Markdown.svelte';
  import Icon from '../../lib/components/Icon.svelte';
  import AgentLogo from '../../lib/components/AgentLogo.svelte';
  import { agentName } from '../../lib/agents';
  import ContextEditor from '../../lib/components/ContextEditor.svelte';
  import { stopDialog } from '../../lib/stop.svelte';
  import ParticipantsEditor from '../../lib/components/ParticipantsEditor.svelte';
  import type { Action, AgentInfo, JobFailure, MeetingContext, QuotaWait } from '../../lib/types';
  import { t, tk, tn } from '../../lib/i18n.svelte';
  import { capabilities } from '../../lib/capabilities.svelte';

  let { detail, reload }: { detail: MeetingDetail; reload: () => Promise<void> } = $props();

  const m = $derived(detail.meeting);
  let version = $state<number | null>(null);
  let shown = $state<Report | null>(null);
  // Asked here and not yet confirmed by the core: from then on, the core's job state says what runs.
  let pending = $state<null | 'correlate' | 'regenerate'>(null);
  // Read from the core (`MeetingContext`): it survives leaving the tab and ends with the job.
  let inProgress = $state<('report' | 'correlate')[]>([]);
  let failure = $state<JobFailure | null>(null);
  const busy = $derived(pending ?? (inProgress.includes('report') ? 'regenerate' : inProgress.includes('correlate') ? 'correlate' : null));

  const current = $derived(detail.report);
  const report = $derived(version && shown && shown.version === version ? shown : current);

  async function pickVersion(v: number) {
    if (!current || v === current.version) {
      version = null;
      return;
    }
    try {
      shown = await api.getReportVersion(m.id, v);
      version = v;
    } catch (e) {
      toastError(e);
    }
  }

  const canCorrelate = $derived(!m.confidential && m.correlation !== 'off' && !!current && m.status !== 'live');
  const correlateHint = $derived(
    m.confidential ? t('Réunion confidentielle : aucun appel à une IA qui quitte l’ordinateur.')
      : m.correlation === 'off' ? t('Corrélation désactivée pour cette réunion.')
      : !current ? t('Il faut d’abord un compte rendu.')
      : t('Croiser le compte rendu avec le code et les connecteurs cochés')
  );

  async function correlate() {
    try {
      pending = 'correlate';
      version = null;
      await api.correlate(m.id);
      toast(t('Corrélation lancée : le compte rendu passera en version suivante.'));
      await refreshSchedule();
    } catch (e) {
      toastError(e);
    } finally {
      pending = null;
    }
  }
  async function regenerate() {
    try {
      pending = 'regenerate';
      version = null;
      await api.regenerateReport(m.id);
      toast(current ? t('Régénération lancée.') : t('Rédaction lancée.'));
      await refreshSchedule();
    } catch (e) {
      toastError(e);
    } finally {
      pending = null;
    }
  }
  const docTitle = $derived(m.title ?? t('Réunion'));
  const docDate = $derived(t('{date} à {time}', { date: shortDate(m.started_at), time: time(m.started_at) }));
  const baseName = $derived(`${m.started_at.slice(0, 10)}-${slug(m.title ?? m.id)}`);

  /** Copie mise en forme : se colle telle quelle dans Teams, Slack, Outlook ou Gmail. */
  async function copy() {
    if (!report) return;
    const ok = await copyRich(reportHtml(docTitle, docDate, report.markdown), `${docTitle} — ${docDate}\n\n${plainText(report.markdown)}`);
    if (ok) toast(t('Compte rendu copié : collez-le dans Teams, Slack ou un mail.'));
    else toastError(t('Copie impossible.'));
  }
  async function copyMarkdown() {
    if (report && (await copyText(report.markdown))) toast(t('Markdown copié.'));
  }
  async function save(format: ExportFormat) {
    try {
      const where = await saveExport(m.id, format, format === 'markdown' ? baseName : `${baseName}-transcription`);
      if (where) toast(t('Enregistré : {file}', { file: where.split('/').pop() ?? '' }));
    } catch (e) {
      toastError(e);
    }
  }
  async function print() {
    if (!report) return;
    try {
      // The notes as typed follow the summary, as in the Markdown export.
      const notes = notesMarkdown(detail.notes, t('Notes prises pendant la réunion'), t('Moment marqué'));
      await printDocument(reportHtml(docTitle, docDate, report.markdown + notes));
    } catch (e) {
      toastError(e);
    }
  }
  const exportItems: MenuItem[] = $derived([
    { label: t('Copier pour Teams, Slack ou un mail'), icon: 'copy', hint: t('mis en forme'), action: copy },
    { label: t('Copier le markdown'), icon: 'copy', action: copyMarkdown },
    { label: t('Imprimer ou enregistrer en PDF…'), icon: 'printer', action: print, separatorBefore: true },
    { label: t('Enregistrer en Markdown…'), icon: 'download', hint: t('.md, avec la transcription'), action: () => save('markdown') },
    { label: t('Transcription en texte…'), icon: 'download', hint: '.txt', action: () => save('txt'), separatorBefore: true },
    { label: t('Sous-titres SRT…'), icon: 'download', hint: '.srt', action: () => save('srt') },
    { label: t('Sous-titres WebVTT…'), icon: 'download', hint: '.vtt', action: () => save('vtt') },
    stenoShareItem(m),
  ]);

  // The status the user last gave each action, until the core has it and the page has reloaded:
  // a reload answered between two quick clicks carries the first one and must not tick the box
  // back. Writes for one action run one at a time, in click order, so the last click wins.
  let wanted = $state<Record<number, Action['status']>>({});
  const writes = new Map<number, Promise<void>>();
  const statusOf = (a: Action) => wanted[a.id] ?? a.status;
  function toggleAction(id: number, done: boolean) {
    const status = done ? 'done' : 'open';
    wanted[id] = status;
    const write = (writes.get(id) ?? Promise.resolve()).then(async () => {
      try {
        await api.setActionStatus(id, status);
        await reload();
      } catch (e) {
        toastError(e);
      }
    });
    writes.set(id, write);
    void write.then(() => {
      if (writes.get(id) !== write) return;
      writes.delete(id);
      delete wanted[id];
    });
  }

  // Mise en page : « En bref » en tête, Décisions et Actions en cartes, le reste en document.
  const parts = $derived(report ? splitReport(report.markdown) : null);
  const brief = $derived(parts?.brief && !isEmptyBody(parts.brief.body) ? parts.brief : null);
  const changes = $derived(parts?.changes && !isEmptyBody(parts.changes.body) ? parts.changes : null);

  // Contexte : résumé dans l'en-tête du panneau ; un changement invite à régénérer.
  let ctx = $state<MeetingContext | null>(null);
  const ctxSummary = $derived.by(() => {
    if (!ctx) return '';
    const bits: string[] = [];
    if (ctx.text.trim()) bits.push(t('contexte'));
    if (ctx.files.length) bits.push(tn(ctx.files.length, '{n} document', '{n} documents'));
    if (ctx.template) bits.push(t('format choisi'));
    return bits.join(' · ');
  });
  let ctxDirty = $state(false);
  // Délai avant la rédaction (pour ajouter du contexte) : compte à rebours et « Rédiger maintenant ».
  let reportAt = $state<number | null>(null);
  let nowMs = $state(Date.now());
  const remaining = $derived(reportAt ? Math.max(0, Math.ceil((reportAt - nowMs) / 1000)) : 0);
  const countdown = $derived(`${Math.floor(remaining / 60)}:${String(remaining % 60).padStart(2, '0')}`);
  async function refreshSchedule() {
    try {
      const c = await api.getMeetingContext(m.id);
      reportAt = c.report_at ? Date.parse(c.report_at) : null;
      quota = c.quota ?? null;
      readJobs(c);
    } catch {
      reportAt = null;
    }
  }
  // Quota de l'agent épuisé : le compte rendu (ou la corrélation) attend, « Réessayer maintenant ».
  let quota = $state<QuotaWait | null>(null);
  const quotaText = $derived.by(() => {
    if (!quota) return '';
    const sameDay = new Date(quota.until).toDateString() === new Date().toDateString();
    return sameDay
      ? t('Quota de {agent} épuisé : nouvel essai automatique à {time}.', { agent: quota.agent, time: time(quota.until) })
      : t('Quota de {agent} épuisé : nouvel essai automatique le {date} à {time}.', { agent: quota.agent, date: shortDate(quota.until), time: time(quota.until) });
  });
  async function retryNow() {
    try {
      await api.reportNow(m.id);
      quota = null;
    } catch (e) {
      toastError(e);
    }
  }
  // « Utiliser Codex pour ce compte rendu ? » : les autres agents installés, au choix de l'utilisateur, cette fois seulement.
  let agents = $state<AgentInfo[]>([]);
  $effect(() => {
    if (quota && !agents.length) api.detectAgents().then((a) => (agents = a)).catch(() => {});
  });
  // The local AI only writes summaries: never offered for a correlation.
  const alternatives = $derived(
    quota
      ? agents.filter((a) => a.installed && !a.error && a.id !== 'custom' && a.name !== quota?.agent && !(a.id === 'local' && quota?.kind !== 'report'))
      : [],
  );
  async function useAgent(a: AgentInfo) {
    try {
      await api.retryWithAgent(m.id, a.id);
      quota = null;
      toast(t('{agent} rédige le compte rendu.', { agent: agentName(a.id, agents) }));
    } catch (e) {
      toastError(e);
    }
  }
  $effect(() => {
    if (!reportAt) return;
    const timer = setInterval(() => {
      nowMs = Date.now();
      if (reportAt && nowMs >= reportAt) refreshSchedule();
    }, 1000);
    return () => clearInterval(timer);
  });
  async function writeNow() {
    try {
      await api.reportNow(m.id);
      reportAt = null;
    } catch (e) {
      toastError(e);
    }
  }
  function readJobs(c: MeetingContext) {
    inProgress = c.in_progress ?? [];
    failure = c.failure ?? null;
  }
  function onContext(c: MeetingContext, user = true) {
    ctx = c;
    if (user) {
      ctxDirty = !!current;
      refreshSchedule();
    }
  }
  // Reads `m.id` on purpose: it runs again each time the page reloads `detail` (a new object), which
  // is how the tab learns that a summary or correlation job ended or failed.
  // It also runs when the window after a stop closes.
  $effect(() => {
    void stopDialog.closed;
    api.getMeetingContext(m.id).then((c) => {
      onContext(c, false);
      reportAt = c.report_at ? Date.parse(c.report_at) : null;
      quota = c.quota ?? null;
      readJobs(c);
      nowMs = Date.now();
    }).catch(() => {});
  });
  const decisions = $derived(parts?.decisions && !isEmptyBody(parts.decisions.body) ? parts.decisions : null);
  const mdActions = $derived(parts?.actions && !isEmptyBody(parts.actions.body) ? parts.actions : null);
  /** Actions extraites (cases à cocher) : seulement pour la version courante du compte rendu. */
  const liveActions = $derived(!version && detail.actions.length ? detail.actions : null);
  const openCount = $derived(detail.actions.filter((a) => statusOf(a) !== 'done').length);
  const countItems = (md: string) => md.split('\n').filter((l) => /^\s*([-*+]|\d+\.)\s+\S/.test(l)).length;

  const KIND: Record<string, string> = { code: tk('Code'), jira: 'Jira', confluence: 'Confluence', datadog: 'Datadog', gitlab: 'GitLab' };
</script>

<div class="wrap">
  {#if report}
    <div class="toolbar row">
      {#if detail.report_versions.length > 1}
        <select class="input ver" value={report.version} onchange={(e) => pickVersion(Number(e.currentTarget.value))} aria-label={t('Version du compte rendu')}>
          {#each [...detail.report_versions].reverse() as v (v.version)}
            <option value={v.version}>{t('Version {v}', { v: v.version })}{v.correlated ? ` · ${t('corrélée')}` : ''} · {shortDate(v.generated_at)} {time(v.generated_at)}</option>
          {/each}
        </select>
      {/if}
      {#if version}<span class="old">{t('Ancienne version')}</span>{/if}
      <span class="grow"></span>
      <AgentGate align="end">
        {#snippet children(off)}
          <button class="btn sm" onclick={correlate} disabled={off || !canCorrelate || !!busy} title={off ? undefined : correlateHint}>
            {#if busy === 'correlate'}<span class="spin" aria-hidden="true"></span>{:else}<Icon name="link2" size={14} />{/if}{busy === 'correlate' ? t('Corrélation…') : t('Corréler')}
          </button>
        {/snippet}
      </AgentGate>
      <button class="btn sm" onclick={regenerate} disabled={(m.confidential && !capabilities.confidential_summary) || !!busy || m.status === 'live'} title={m.confidential ? t('Relancer le compte rendu avec l’IA locale (nouvelle version)') : t('Relancer le compte rendu (nouvelle version)')}>
        {#if busy === 'regenerate'}<span class="spin" aria-hidden="true"></span>{:else}<Icon name="refresh" size={14} />{/if}{busy === 'regenerate' ? t('Régénération…') : t('Régénérer')}
      </button>
      <span class="vsep" aria-hidden="true"></span>
      <button class="btn sm icon ghost" onclick={copy} title={t('Copier le compte rendu mis en forme (Teams, Slack, mail)')} aria-label={t('Copier le compte rendu')}><Icon name="copy" size={15} /></button>
      <Menu icon="share" items={exportItems} title={t('Exporter')} />
    </div>

    <p class="faint small gen">{#if report.provider}<AgentLogo id={report.provider} name={agentName(report.provider)} size={14} />{:else}<Icon name="ask" size={12} />{/if}<span class="ellipsis">{report.provider ? t('Généré par {agent} à', { agent: agentName(report.provider) }) : t('Généré à')} <span class="tnum">{time(report.generated_at)}</span>{report.model ? ` · ${report.model}` : ''}</span></p>

    {#if !m.confidential}
      <details class="ctxbox">
        <summary><Icon name="paperclip" size={14} />{t('Contexte, documents et format')}{#if ctxSummary}<span class="faint small">{' — '}{ctxSummary}</span>{/if}</summary>
        <div class="ctxbody">
          {#key stopDialog.closed}<ContextEditor meetingId={m.id} onchange={(c) => onContext(c)} />{/key}
          <p class="lbl-p">{t('Participants')}</p>
          <ParticipantsEditor meetingId={m.id} onchange={() => (ctxDirty = !!current)} />
          {#if ctxDirty}
            <div class="row redo">
              <p class="small muted grow">{t('Régénérez le compte rendu pour tenir compte de ces changements (l’ancienne version reste consultable).')}</p>
              <button class="btn sm primary" onclick={() => { ctxDirty = false; regenerate(); }} disabled={!!busy || m.status === 'live'}><Icon name="refresh" size={14} />{t('Régénérer')}</button>
            </div>
          {/if}
        </div>
      </details>
    {/if}

    {#if quota}
      <div class="quota row" role="status">
        <Icon name="warn" size={15} />
        <p class="grow small">{quota.kind === 'correlate' ? t('Corrélation en attente.') : t('Nouvelle version en attente.')} {quotaText}</p>
        <button class="btn sm" onclick={retryNow}>{t('Réessayer maintenant')}</button>
        {#each alternatives as a (a.id)}
          <button class="btn sm" onclick={() => useAgent(a)}>{quota.kind === 'correlate' ? t('Utiliser {agent} pour cette corrélation', { agent: agentName(a.id, agents) }) : t('Utiliser {agent} pour ce compte rendu', { agent: agentName(a.id, agents) })}</button>
        {/each}
      </div>
    {/if}

    {#if failure && !busy}
      <div class="failed row" role="alert">
        <Icon name="warn" size={15} />
        <div class="grow">
          <p class="small"><strong>{failure.kind === 'correlate' ? t('La dernière corrélation a échoué.') : t('La dernière régénération du compte rendu a échoué.')}</strong></p>
          {#if failure.error}<p class="small why">{failure.error}</p>{/if}
        </div>
      </div>
    {/if}

    <!-- A new version is on its way: said here and announced, while the current one stays fully
         readable (no fading, issue #285). Always in the page so that its text is announced. -->
    <div role="status">
      {#if busy}
        <p class="preparing row small"><span class="spin" aria-hidden="true"></span><span>{busy === 'correlate'
          ? t('Corrélation en cours : une nouvelle version du compte rendu arrive. Celle-ci reste lisible en attendant.')
          : t('Nouvelle version du compte rendu en préparation. Celle-ci reste lisible en attendant.')}</span></p>
      {/if}
    </div>
    <article class="report" aria-busy={busy ? 'true' : undefined} lang={reportLang(m.project_id)}>
      {#if changes}
        <section class="rcard chg" aria-labelledby="rp-chg">
          <h2 class="rc-h" id="rp-chg"><span class="rc-ic"><Icon name="warn" size={14} stroke={1.8} /></span>{t('Changements importants')}</h2>
          <div class="rc-body"><Markdown source={changes.body} /></div>
        </section>
      {/if}
      {#if brief}
        <section class="brief" aria-labelledby="rp-brief">
          <h2 class="brief-h" id="rp-brief"><Icon name="ask" size={14} stroke={1.8} />{brief.heading}</h2>
          <div class="brief-body"><Markdown source={brief.body} /></div>
        </section>
      {/if}

      {#if decisions}
        <section class="rcard dec" aria-labelledby="rp-dec">
          <h2 class="rc-h" id="rp-dec">
            <span class="rc-ic"><Icon name="flag" size={14} stroke={1.8} /></span>
            {t('Décisions')}
            {#if countItems(decisions.body)}<span class="bc">{countItems(decisions.body)}</span>{/if}
          </h2>
          <div class="rc-body"><Markdown source={decisions.body} /></div>
        </section>
      {/if}

      {#if liveActions}
        <section class="rcard act" aria-labelledby="rp-act">
          <h2 class="rc-h" id="rp-act">
            <span class="rc-ic"><Icon name="checkcircle" size={14} stroke={1.8} /></span>
            {t('Actions')}
            <span class="bc" title={t('{open} à faire sur {total}', { open: openCount, total: liveActions.length })}>{liveActions.length - openCount}/{liveActions.length}</span>
          </h2>
          <ul class="actions">
            {#each liveActions as a (a.id)}
              <li class:done={statusOf(a) === 'done'}>
                <label class="check">
                  <input class="tick" type="checkbox" checked={statusOf(a) === 'done'} onchange={(e) => toggleAction(a.id, e.currentTarget.checked)} />
                  <span class="grow">{a.text}</span>
                </label>
                <span class="who small">{#if a.owner}<span class="avatar xs" style="--c: {speakerColor(a.owner)}" aria-hidden="true">{initial(speakerName(a.owner, detail.speakers))}</span>{/if}{a.owner ? speakerName(a.owner, detail.speakers) : '—'}{#if a.due}<span class="due tnum">{shortDate(a.due)}</span>{/if}</span>
              </li>
            {/each}
          </ul>
        </section>
      {:else if mdActions}
        <section class="rcard act" aria-labelledby="rp-act">
          <h2 class="rc-h" id="rp-act">
            <span class="rc-ic"><Icon name="checkcircle" size={14} stroke={1.8} /></span>
            {t('Actions')}
          </h2>
          <div class="rc-body md-actions"><Markdown source={mdActions.body} /></div>
        </section>
      {/if}

      {#if parts?.rest}
        <div class="doc"><Markdown source={parts.rest} /></div>
      {/if}
    </article>

    {#if detail.refs.length}
      <section class="block">
        <h2 class="bh">{t('Liens avec le code et les outils')} <span class="bc">{detail.refs.length}</span></h2>
        <ul class="refs card">
          {#each detail.refs as r (r.id)}
            <li>
              <span class="kind">{KIND[r.kind] ? t(KIND[r.kind]) : r.kind}</span>
              <div class="grow">
                {#if r.url}
                  <button class="reflink" onclick={() => openExternal(r.url!)} title={r.url}><code>{r.ref}</code><Icon name="external" size={11} /></button>
                {:else}
                  <code>{r.ref}</code>
                {/if}
                {#if r.title}<span class="muted">{' — '}{r.title}</span>{/if}
                {#if r.note}<p class="faint small note">{r.note}</p>{/if}
              </div>
              {#if r.verified}<span class="badge ok" title={t('Vérifié par l’agent')}><Icon name="check" size={11} stroke={2.2} />{t('Vérifié')}</span>
              {:else}<span class="badge warn" title={t('Non vérifié : à confirmer')}>{t('Supposé')}</span>{/if}
            </li>
          {/each}
        </ul>
      </section>
    {/if}

    {#if detail.drafts.length}
      <section class="block">
        <h2 class="bh">{t('Brouillons')}</h2>
        <p class="faint small">{t('Jamais publiés par Sténo : copiez-les si vous voulez les utiliser.')}</p>
        {#each detail.drafts as d (d.id)}
          <div class="draft card">
            <div class="row">
              <span class="badge outline">{d.kind === 'jira_comment' ? t('Commentaire Jira') : d.kind}</span>
              {#if d.target}<code>{d.target}</code>{/if}
              <span class="grow"></span>
              <button class="btn sm ghost" onclick={async () => (await copyText(d.body)) && toast(t('Brouillon copié.'))}><Icon name="copy" size={13} />{t('Copier')}</button>
            </div>
            <p class="body">{d.body}</p>
          </div>
        {/each}
      </section>
    {/if}
  {:else}
    <div class="empty">
      <Icon name="note" size={24} stroke={1.5} />
      {#if m.confidential && !capabilities.confidential_summary}
        <h2>{t('Réunion confidentielle')}</h2>
        <p>{t('Aucun compte rendu : aucun appel à une IA qui quitte l’ordinateur. L’IA locale peut le rédiger sur cet ordinateur (Réglages → Agent IA → IA locale, et Réglages → Confidentialité).')}</p>
      {:else if m.confidential && m.status !== 'live' && m.status !== 'processing' && !busy && failure?.kind !== 'report'}
        <h2>{t('Réunion confidentielle')}</h2>
        <p>{t('Le compte rendu est rédigé sur cet ordinateur par l’IA locale, jamais par l’agent IA choisi.')}</p>
        <button class="btn primary" onclick={regenerate}>{t('Générer le compte rendu avec l’IA locale')}</button>
      {:else if m.status === 'live'}
        <h2>{t('Réunion en cours')}</h2>
        <p>{t('Le compte rendu se rédige une fois la réunion terminée.')}</p>
      {:else if quota}
        <h2>{t('Compte rendu en attente de quota')}</h2>
        <p>{quotaText} {t('La transcription est conservée ; vous pouvez aussi choisir un autre agent dans les réglages.')}</p>
        <button class="btn primary" onclick={retryNow}>{t('Réessayer maintenant')}</button>
        {#if alternatives.length}
          <p class="small muted alt">{t('Ou, cette fois seulement, envoyer la transcription à un autre agent installé :')}</p>
          <div class="row alts">
            {#each alternatives as a (a.id)}
              <button class="btn" onclick={() => useAgent(a)}>{t('Utiliser {agent} pour ce compte rendu', { agent: agentName(a.id, agents) })}</button>
            {/each}
          </div>
        {/if}
      {:else if remaining > 0}
        <h2>{t('Rédaction du compte rendu dans')} <span class="tnum">{countdown}</span></h2>
        <p>{t('Vous pouvez encore ajouter du contexte, des documents ou choisir le format ci-dessous. Chaque modification laisse au moins 30 s de plus.')}</p>
        <button class="btn primary" onclick={writeNow}>{t('Rédiger maintenant')}</button>
      {:else if m.status === 'processing' || busy}
        <h2>{t('Compte rendu en préparation…')}</h2>
        <p>{t('Il apparaîtra ici dès qu’il sera prêt.')}</p>
      {:else if failure?.kind === 'report'}
        <h2>{t('Le compte rendu n’a pas pu être rédigé')}</h2>
        {#if failure.error}<p class="why">{failure.error}</p>{/if}
        <button class="btn primary" onclick={regenerate}>{t('Réessayer')}</button>
      {:else}
        <h2>{t('Pas encore de compte rendu')}</h2>
        <p>{t('Rédigez-le quand vous voulez, après avoir ajouté au besoin du contexte ou des documents ci-dessous.')}</p>
        <button class="btn primary" onclick={regenerate}>{t('Générer le compte rendu')}</button>
      {/if}
    </div>
    {#if !m.confidential}
      <section class="ctxempty">
        <h2 class="bh"><Icon name="paperclip" size={15} />{t('Contexte, documents et format')} <span class="faint small">{t('facultatif')}</span></h2>
        {#if m.status === 'processing' && remaining === 0}<p class="faint small hint">{t('Ajouté avant la fin de la préparation, il est pris en compte ; sinon, régénérez le compte rendu ensuite.')}</p>{/if}
        {#key stopDialog.closed}<ContextEditor meetingId={m.id} onchange={(c) => onContext(c, false)} />{/key}
      </section>
    {/if}
  {/if}
</div>

<style>
  .wrap { padding: 0 32px 56px; max-width: calc(72ch + 64px); font-size: var(--fs-body); }
  .toolbar {
    gap: 6px;
    padding: 14px 0 12px;
    margin-bottom: 22px;
    border-bottom: 1px solid var(--line);
    position: sticky;
    top: 0;
    background: var(--surface);
    z-index: 2;
    font-size: var(--fs-ui);
  }
  .ver { width: auto; height: 28px; font-size: var(--fs-meta); max-width: 260px; font-weight: 500; }
  .gen { display: flex; align-items: center; gap: 6px; margin: -8px 0 18px; }
  .old { display: inline-flex; height: 20px; align-items: center; padding: 0 8px; margin-left: 4px; border-radius: var(--r-pill); background: var(--warn-soft); color: var(--warn-text); font-weight: 500; font-size: var(--fs-micro); }
  .quota { gap: 8px; align-items: center; padding: 10px 12px; margin: -6px 0 18px; border-radius: var(--radius); background: var(--warn-soft); color: var(--warn-text); }
  .quota { flex-wrap: wrap; }
  .quota p { margin: 0; color: var(--text); }
  .failed { gap: 8px; align-items: flex-start; padding: 10px 12px; margin: -6px 0 18px; border-radius: var(--radius); background: var(--err-soft); color: var(--err-text); }
  .failed p { margin: 0; color: var(--text); }
  .why { white-space: pre-wrap; overflow-wrap: anywhere; }
  .alt { margin: 14px 0 6px; }
  .alts { gap: 6px; flex-wrap: wrap; justify-content: center; }
  .vsep { width: 1px; height: 18px; background: var(--line-strong); margin: 0 2px; }
  .preparing { gap: 8px; align-items: center; padding: 10px 12px; margin: -6px 0 18px; border-radius: var(--radius); background: var(--accent-soft); color: var(--text); }
  .report :global(.md > h1:first-child) { display: none; }

  /* « En bref » : mis en avant, un cran au-dessus. */
  .brief {
    position: relative;
    padding: 18px 22px 16px;
    margin-bottom: 18px;
    border-radius: 14px;
    background:
      radial-gradient(120% 140% at 0% 0%, color-mix(in srgb, var(--accent) 11%, transparent), transparent 60%),
      color-mix(in srgb, var(--accent) 4%, var(--surface));
    box-shadow: inset 0 0 0 1px var(--accent-line), var(--shadow-sm);
    overflow: hidden;
  }
  .brief-h {
    display: flex;
    align-items: center;
    gap: 7px;
    margin-bottom: 8px;
    font-size: var(--fs-micro);
    font-weight: 650;
    letter-spacing: 0.07em;
    text-transform: uppercase;
    color: var(--accent-text);
  }
  .brief-body :global(.md) { font-size: 15.5px; line-height: 1.62; letter-spacing: -0.006em; }
  .brief-body :global(.md ul) { padding-left: 20px; margin-bottom: 0; }
  .brief-body :global(.md li) { margin: 4px 0; }
  .brief-body :global(.md p:last-child) { margin-bottom: 0; }

  /* Décisions et Actions : cartes */
  .rcard {
    margin-bottom: 14px;
    border-radius: 14px;
    background: var(--surface);
    border: 1px solid var(--line);
    box-shadow: var(--shadow-sm);
    overflow: hidden;
  }
  .rc-h {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 12px 16px 10px;
    font-size: var(--fs-ui);
    font-weight: 600;
    letter-spacing: -0.005em;
    border-bottom: 1px solid var(--line);
  }
  .rc-ic { width: 24px; height: 24px; border-radius: 7px; display: grid; place-items: center; flex: none; }
  .dec .rc-ic { color: var(--accent-text); background: var(--accent-soft); }
  .act .rc-ic { color: var(--ok); background: var(--ok-soft); }
  .rc-body :global(.md) { font-size: var(--fs-body); }
  .rc-body :global(.md > ul), .rc-body :global(.md > ol) { list-style: none; margin: 0; padding: 0; }
  .rc-body :global(.md > ul > li), .rc-body :global(.md > ol > li) {
    position: relative;
    margin: 0;
    padding: 10px 16px 10px 40px;
    border-top: 1px solid var(--line);
    line-height: 1.5;
  }
  .rc-body :global(.md > ul > li:first-child), .rc-body :global(.md > ol > li:first-child) { border-top: 0; }
  .dec .rc-body :global(.md > ul > li::before) {
    content: '';
    position: absolute;
    left: 19px;
    top: 17px;
    width: 7px;
    height: 7px;
    border-radius: 2px;
    transform: rotate(45deg);
    background: var(--accent);
    box-shadow: 0 0 0 3px var(--accent-soft-2);
  }
  .md-actions :global(.md > ul > li::before) {
    content: '';
    position: absolute;
    left: 16px;
    top: 12px;
    width: 14px;
    height: 14px;
    border-radius: 5px;
    box-shadow: inset 0 0 0 1.5px var(--text-3);
  }
  .rc-body :global(.md > p) { padding: 12px 16px; margin: 0; }
  .rc-body :global(.md > table) { margin: 0; border: 0; border-radius: 0; }
  .doc { margin-top: 30px; }
  .chg { border-color: color-mix(in srgb, var(--warn) 40%, var(--line)); }
  .chg .rc-ic { color: var(--warn); background: var(--warn-soft); }
  .ctxbox { margin: -6px 0 20px; border: 1px solid var(--line); border-radius: 12px; background: var(--surface); }
  .ctxbox summary { display: flex; align-items: center; gap: 8px; padding: 10px 14px; cursor: pointer; font-weight: 600; font-size: var(--fs-ui); color: var(--text-2); list-style: none; }
  .ctxbox summary::-webkit-details-marker { display: none; }
  .ctxbox[open] summary { border-bottom: 1px solid var(--line); }
  .ctxbody { padding: 14px; }
  .redo { margin-top: 12px; gap: 10px; align-items: center; padding: 10px 12px; border-radius: 10px; background: var(--accent-soft); }
  .ctxempty { margin-top: 28px; }
  .lbl-p { font-weight: 600; font-size: var(--fs-ui); margin: 14px 0 8px; }
  .ctxempty .hint { margin: -4px 0 10px; }
  .block { margin-top: 34px; }
  .bh { display: flex; align-items: center; gap: 8px; font-size: var(--fs-h3); margin-bottom: 10px; }
  .bc { font-size: var(--fs-micro); font-weight: 600; color: var(--text-2); background: var(--surface-2); border-radius: var(--r-pill); padding: 1px 7px; font-variant-numeric: tabular-nums; }
  .actions, .refs { list-style: none; margin: 0; padding: 4px 0; overflow: hidden; }
  .actions { padding: 0; }
  .actions li { display: flex; align-items: center; gap: 12px; padding: 10px 16px; border-top: 1px solid var(--line); transition: background var(--t-fast) var(--ease); }
  .actions li:first-child, .refs li:first-child { border-top: 0; }
  .actions li:hover { background: var(--hover); }
  .actions li .check { flex: 1; gap: 12px; align-items: center; }
  .actions li.done .check span { color: var(--text-3); text-decoration: line-through; text-decoration-color: var(--line-strong); }
  .who { display: inline-flex; align-items: center; gap: 6px; color: var(--text-2); flex: none; }
  .avatar.xs { width: 20px; height: 20px; font-size: 10px; }
  .due { color: var(--text-3); margin-left: 4px; padding-left: 8px; border-left: 1px solid var(--line-strong); }
  .refs li { display: flex; align-items: flex-start; gap: 12px; padding: 10px 14px; border-top: 1px solid var(--line); }
  .kind {
    flex: none;
    min-width: 76px;
    height: 20px;
    display: inline-grid;
    place-items: center;
    padding: 0 8px;
    border-radius: var(--r-pill);
    font-size: var(--fs-micro);
    font-weight: 600;
    color: var(--text-2);
    background: var(--surface-2);
    box-shadow: inset 0 0 0 1px var(--line);
  }
  code { padding: 1px 6px; border-radius: 6px; background: var(--surface-2); box-shadow: inset 0 0 0 1px var(--line); font-size: 12px; }
  .reflink { all: unset; cursor: pointer; display: inline-flex; align-items: center; gap: 4px; color: var(--accent-text); }
  .reflink:hover code { box-shadow: inset 0 0 0 1px var(--accent-line); }
  .reflink:focus-visible { outline: 2px solid var(--focus); border-radius: 4px; }
  .note { margin-top: 3px; }
  .draft { padding: 12px 14px; margin-top: 10px; }
  .draft .body { margin-top: 10px; white-space: pre-wrap; color: var(--text-2); line-height: 1.55; }
  .spin {
    width: 12px;
    height: 12px;
    border: 1.5px solid currentColor;
    border-right-color: transparent;
    border-radius: 50%;
    animation: spin 0.8s linear infinite;
  }
  @keyframes spin { to { transform: rotate(360deg); } }

  /* Narrow window (text zoomed in): the toolbar wraps and long code paths break, instead of
     going out of the window. */
  @media (max-width: 680px) {
    .toolbar { flex-wrap: wrap; }
    .reflink { max-width: 100%; }
    .reflink code { overflow-wrap: anywhere; }
  }
</style>
