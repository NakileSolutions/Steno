import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { MeetingContext, MeetingDetail } from '../types';
import ReportTab from '../../routes/meeting/ReportTab.svelte';

const mocks = vi.hoisted(() => ({
  getMeetingContext: vi.fn(),
  regenerateReport: vi.fn(),
  correlate: vi.fn(),
}));
vi.mock('../api', () => ({
  isTauri: false,
  openExternal: async () => {},
  // Every other call answers an empty list: the tab only needs the ones above.
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => []) }),
  onEvent: () => () => {},
}));

const MD = '# Revue Nova\n\n## En bref\n- Planning à revoir\n';

function detail(): MeetingDetail {
  return {
    meeting: {
      id: 'synthetic-nova', title: 'Revue Nova', title_source: 'user', started_at: '2026-11-24T10:00:00+01:00',
      ended_at: '2026-11-24T10:45:00+01:00', status: 'done', confidential: false, agent_provider: null,
      correlation: 'on_demand', call_app: null, project_id: null,
    },
    speakers: [], notes: [], requests: [], refs: [], decisions: [], actions: [], drafts: [],
    report: { meeting_id: 'synthetic-nova', markdown: MD, generated_at: '2026-11-24T10:50:00+01:00', provider: null, model: null, correlated: false, version: 1 },
    report_versions: [{ version: 1, generated_at: '2026-11-24T10:50:00+01:00', correlated: false }],
  };
}

function context(extra: Partial<MeetingContext> = {}): MeetingContext {
  return { meeting_id: 'synthetic-nova', text: '', template: null, files: [], report_at: null, quota: null, in_progress: [], failure: null, ...extra };
}

async function settle() {
  for (let i = 0; i < 6; i++) await tick();
  flushSync();
}

const button = (name: RegExp) =>
  [...document.querySelectorAll('button')].find((b) => name.test(b.textContent ?? '')) as HTMLButtonElement | undefined;

describe('ReportTab: summary and correlation in progress', () => {
  let target: HTMLElement;
  let app: ReturnType<typeof mount> | null = null;

  beforeEach(() => {
    target = document.createElement('div');
    document.body.appendChild(target);
    mocks.regenerateReport.mockResolvedValue(null);
    mocks.correlate.mockResolvedValue(null);
  });
  afterEach(() => {
    if (app) unmount(app);
    app = null;
    target.remove();
  });

  it('stops spinning and shows why when the regeneration fails', async () => {
    mocks.getMeetingContext.mockResolvedValue(context());
    // The meeting window reloads the detail on each core event: a new object each time.
    const props = $state({ detail: detail(), reload: async () => {} });
    app = mount(ReportTab, { target, props });
    await settle();

    mocks.getMeetingContext.mockResolvedValue(context({ in_progress: ['report'] }));
    button(/^Régénérer$/)!.click();
    await settle();
    expect(mocks.regenerateReport).toHaveBeenCalledWith('synthetic-nova');
    expect(button(/Régénération…/)?.disabled).toBe(true);
    expect(button(/Corréler/)?.disabled).toBe(true);
    // The current report stays readable (no fading, issue #285): the wait is said and announced.
    expect(target.querySelector('article.report[aria-busy="true"]')).not.toBeNull();
    expect(target.querySelector('article.report')?.classList.contains('stale')).toBe(false);
    expect(target.querySelector('[role="status"]')?.textContent).toContain('Nouvelle version du compte rendu en préparation.');

    // The agent fails: no new version, the core says the job failed and why.
    mocks.getMeetingContext.mockResolvedValue(context({ failure: { kind: 'report', error: 'Codex a échoué : jeton expiré' } }));
    props.detail = { ...detail(), meeting: { ...detail().meeting, status: 'error' } };
    await settle();
    expect(button(/Régénération…/)).toBeUndefined();
    expect(button(/^Régénérer$/)?.disabled).toBe(false);
    expect(target.querySelector('article.report[aria-busy="true"]')).toBeNull();
    expect(target.querySelector('[role="status"]')?.textContent?.trim()).toBe('');
    expect(target.textContent).toContain('La dernière régénération du compte rendu a échoué.');
    expect(target.textContent).toContain('Codex a échoué : jeton expiré');
  });

  it('shows a failed correlation and lets it start again', async () => {
    mocks.getMeetingContext.mockResolvedValue(context({ failure: { kind: 'correlate', error: 'dépôt illisible' } }));
    app = mount(ReportTab, { target, props: { detail: detail(), reload: async () => {} } });
    await settle();
    expect(target.textContent).toContain('La dernière corrélation a échoué.');
    expect(target.textContent).toContain('dépôt illisible');
    expect(button(/^Corréler$/)?.disabled).toBe(false);
  });

  it('keeps a running job in progress when the tab is opened again', async () => {
    // Coming back to the tab mounts it afresh: only the core knows the correlation still runs.
    mocks.getMeetingContext.mockResolvedValue(context({ in_progress: ['correlate'] }));
    app = mount(ReportTab, { target, props: { detail: detail(), reload: async () => {} } });
    await settle();
    expect(button(/Corrélation…/)?.disabled).toBe(true);
    expect(button(/^Régénérer$/)?.disabled).toBe(true);
    expect(target.querySelector('article.report[aria-busy="true"]')).not.toBeNull();
    expect(target.querySelector('[role="status"]')?.textContent).toContain('Corrélation en cours : une nouvelle version du compte rendu arrive.');
  });

  it('shows the summary failure where the summary would be', async () => {
    mocks.getMeetingContext.mockResolvedValue(context({ failure: { kind: 'report', error: 'Codex introuvable' } }));
    const d = { ...detail(), report: null, report_versions: [], meeting: { ...detail().meeting, status: 'error' as const } };
    app = mount(ReportTab, { target, props: { detail: d, reload: async () => {} } });
    await settle();
    expect(target.textContent).toContain('Le compte rendu n’a pas pu être rédigé');
    expect(target.textContent).toContain('Codex introuvable');
    expect(button(/Réessayer/)?.disabled).toBe(false);
  });
});
