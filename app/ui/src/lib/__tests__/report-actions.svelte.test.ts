import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Action, MeetingDetail } from '../types';
import ReportTab from '../../routes/meeting/ReportTab.svelte';

const mocks = vi.hoisted(() => ({
  setActionStatus: vi.fn(),
  getMeetingContext: vi.fn(async () => ({
    meeting_id: 'synthetic-heron', text: '', template: null, files: [], report_at: null, quota: null, in_progress: [], failure: null,
  })),
}));
vi.mock('../api', () => ({
  isTauri: false,
  openExternal: async () => {},
  // Every other call answers an empty list: the tab only needs the ones above.
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => []) }),
  onEvent: () => () => {},
}));

const MD = '# Point Héron\n\n## En bref\n- Rien de bloquant\n\n## Actions\n- Préparer la démo du tableau de bord\n';

function detail(status: Action['status']): MeetingDetail {
  return {
    meeting: {
      id: 'synthetic-heron', title: 'Point Héron', title_source: 'user', started_at: '2026-11-24T10:00:00+01:00',
      ended_at: '2026-11-24T10:30:00+01:00', status: 'done', confidential: false, agent_provider: null,
      correlation: 'on_demand', call_app: null, project_id: null,
    },
    speakers: [], notes: [], requests: [], refs: [], decisions: [], drafts: [],
    actions: [{ id: 7, meeting_id: 'synthetic-heron', owner: null, text: 'Préparer la démo du tableau de bord', due: null, status }],
    report: { meeting_id: 'synthetic-heron', markdown: MD, generated_at: '2026-11-24T10:35:00+01:00', provider: null, model: null, correlated: false, version: 1 },
    report_versions: [{ version: 1, generated_at: '2026-11-24T10:35:00+01:00', correlated: false }],
  };
}

function deferred() {
  let resolve!: () => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<void>((ok, ko) => ((resolve = ok), (reject = ko)));
  return { promise, resolve, reject };
}

async function settle() {
  for (let i = 0; i < 6; i++) await tick();
  flushSync();
}

describe('ReportTab: ticking an action', () => {
  let target: HTMLElement;
  let app: ReturnType<typeof mount> | null = null;
  // Each write to the core and each page reload waits until the test lets it finish.
  let writes: { status: string; done: ReturnType<typeof deferred> }[];
  let reloads: ReturnType<typeof deferred>[];
  let props: { detail: MeetingDetail; reload: () => Promise<void> };

  const box = () => target.querySelector<HTMLInputElement>('ul.actions input[type="checkbox"]')!;

  beforeEach(() => {
    target = document.createElement('div');
    document.body.appendChild(target);
    writes = [];
    reloads = [];
    mocks.setActionStatus.mockReset().mockImplementation((_id: number, status: string) => {
      const done = deferred();
      writes.push({ status, done });
      return done.promise;
    });
    const state = $state({
      detail: detail('open'),
      reload: () => {
        const d = deferred();
        reloads.push(d);
        return d.promise;
      },
    });
    props = state;
    app = mount(ReportTab, { target, props });
    flushSync();
  });
  afterEach(() => {
    if (app) unmount(app);
    app = null;
    target.remove();
  });

  it('keeps the box unticked when a reload from before the untick lands after it', async () => {
    box().click();
    await settle();
    expect(writes.map((w) => w.status)).toEqual(['done']);
    writes[0].done.resolve();
    await settle();
    expect(reloads).toHaveLength(1);

    // Unticked again while the page still reloads the meeting as it was after the first click.
    box().click();
    await settle();
    expect(box().checked).toBe(false);
    props.detail = detail('done');
    reloads[0].resolve();
    await settle();
    expect(box().checked).toBe(false);

    // The second click is written next, and the meeting the core then sends agrees with it.
    expect(writes.map((w) => w.status)).toEqual(['done', 'open']);
    writes[1].done.resolve();
    await settle();
    props.detail = detail('open');
    reloads[1].resolve();
    await settle();
    expect(box().checked).toBe(false);
  });

  it('writes two quick clicks in order, the second once the first is done', async () => {
    box().click();
    box().click();
    await settle();
    // Sent together, a slower first write could reach the core last and leave the action done.
    expect(writes.map((w) => w.status)).toEqual(['done']);
    expect(box().checked).toBe(false);

    writes[0].done.resolve();
    await settle();
    props.detail = detail('done');
    reloads[0].resolve();
    await settle();
    expect(box().checked).toBe(false);
    expect(writes.map((w) => w.status)).toEqual(['done', 'open']);
  });

  it('shows the core’s state again when the write fails', async () => {
    box().click();
    await settle();
    expect(box().checked).toBe(true);
    writes[0].done.reject(new Error('base verrouillée'));
    await settle();
    expect(reloads).toHaveLength(0);
    expect(box().checked).toBe(false);
  });
});
