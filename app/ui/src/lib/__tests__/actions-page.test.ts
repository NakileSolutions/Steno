import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Action, ActionFilter, Decision, MeetingSummary } from '../types';
import { projects } from '../projects.svelte';
import { toasts } from '../ui.svelte';
import Actions from '../../routes/Actions.svelte';

const mocks = vi.hoisted(() => ({ listActions: vi.fn(), listDecisions: vi.fn(), listMeetings: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onResync: () => () => {},
  onEvent: () => () => {},
}));

const action = (id: number, text: string, owner: string, status: Action['status'] = 'open'): Action => ({
  id, meeting_id: 'm-recent', owner, text, due: null, status, meeting_title: 'Point Orion', meeting_started_at: '2026-11-30T09:00:00+01:00',
});
const decision: Decision = {
  id: 7, meeting_id: 'm-old', text: 'Garder Postgres pour la facturation', created_at: '2023-03-06T10:00:00+01:00', meeting_title: 'Kickoff Nova',
};
/** The 500 most recent meetings, none of them the decision's. */
const recent = Array.from({ length: 500 }, (_, i) => ({ id: `m-${i}`, title: `Daily ${i}` }) as unknown as MeetingSummary);

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

function choose(label: string, value: string) {
  const select = target.querySelector<HTMLSelectElement>(`select[aria-label="${label}"]`)!;
  select.value = value;
  select.dispatchEvent(new Event('change', { bubbles: true }));
}

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  mocks.listActions.mockReset();
  mocks.listActions.mockImplementation(async (f: ActionFilter) =>
    [action(1, 'Relancer le fournisseur', 'Inès'), action(2, 'Mettre à jour la maquette', 'Malo', 'done')].filter((a) => !f.status || a.status === f.status),
  );
  mocks.listDecisions.mockReset();
  mocks.listDecisions.mockResolvedValue([decision]);
  mocks.listMeetings.mockReset();
  mocks.listMeetings.mockResolvedValue(recent);
  toasts.list = [];
  projects.list = [];
  projects.loaded = true;
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
});

describe('Actions page', () => {
  it('names the meeting of a decision older than the 500 most recent meetings', async () => {
    component = mount(Actions, { target });
    await settle();
    [...target.querySelectorAll<HTMLButtonElement>('[role="tab"]')].find((b) => b.textContent === 'Décisions')!.click();
    await settle();
    const link = target.querySelector<HTMLAnchorElement>('a[href$="/meetings/m-old"]');
    expect(link?.textContent?.trim()).toBe('Kickoff Nova');
  });

  it('only fetches the filtered actions again when an action filter changes', async () => {
    component = mount(Actions, { target });
    await settle();
    const decisions = mocks.listDecisions.mock.calls.length;
    const actions = mocks.listActions.mock.calls.length;
    const meetings = mocks.listMeetings.mock.calls.length;

    choose('Statut', 'done');
    await settle();
    choose('Personne', 'Malo');
    await settle();

    expect(mocks.listActions.mock.calls.slice(actions)).toEqual([[{ status: 'done' }], [{ status: 'done', owner: 'Malo' }]]);
    expect(mocks.listDecisions.mock.calls.length).toBe(decisions);
    expect(mocks.listMeetings.mock.calls.length).toBe(meetings);
    expect(target.querySelector('.list .txt')?.textContent).toBe('Mettre à jour la maquette');
  });

  it('keeps the actions of the last filter when an older answer comes back after it', async () => {
    component = mount(Actions, { target });
    await settle();
    const held: ((a: Action[]) => void)[] = [];
    mocks.listActions.mockImplementation(() => new Promise<Action[]>((resolve) => held.push(resolve)));

    choose('Statut', 'done');
    await settle();
    choose('Statut', 'all');
    await settle();
    expect(held).toHaveLength(2);
    held[1]([action(3, 'Préparer la démo', 'Inès')]);
    await settle();
    held[0]([action(2, 'Mettre à jour la maquette', 'Malo', 'done')]);
    await settle();

    expect([...target.querySelectorAll('.list .txt')].map((e) => e.textContent)).toEqual(['Préparer la démo']);
  });
});
