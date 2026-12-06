import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Meeting, MeetingDetail } from '../types';
import { createMockBackend } from '../mock';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import MeetingDetailView from '../../routes/MeetingDetail.svelte';

const mocks = vi.hoisted(() => ({ getMeeting: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  // Every other call answers nothing: the header only needs the meeting.
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const ID = 'm-190';
const detail = (status: Meeting['status']): MeetingDetail => ({
  meeting: {
    id: ID, title: 'Synthetic interview', title_source: 'user', started_at: '2026-11-24T10:00:00+01:00',
    ended_at: status === 'live' ? null : '2026-11-24T10:30:00+01:00', status, confidential: false, agent_provider: null,
    correlation: 'off', call_app: null, project_id: null,
  },
  speakers: [], notes: [], requests: [], report: null, report_versions: [], refs: [],
  decisions: [], actions: [], drafts: [],
});

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement | null = null;

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target?.remove();
});

async function open(status: Meeting['status']) {
  mocks.getMeeting.mockResolvedValue(detail(status));
  router.route = { path: `/meetings/${ID}`, parts: ['meetings', ID], query: {} };
  projects.list = [];
  projects.loaded = true;
  target = document.createElement('div');
  document.body.appendChild(target);
  component = mount(MeetingDetailView, { target, props: { id: ID } });
  await settle();
  return target.querySelector<HTMLButtonElement>('button[aria-label="Supprimer la réunion"]')!;
}

// Issue #190: listening never stops on its own, so the meeting being listened to cannot be deleted.
describe('the meeting being listened to', () => {
  it('has its delete button disabled, with the reason', async () => {
    const trash = await open('live');
    expect(trash.disabled).toBe(true);
    expect(trash.title).toBe('Arrêtez l’écoute pour supprimer cette réunion');
  });

  it('can be deleted once it has ended', async () => {
    const trash = await open('done');
    expect(trash.disabled).toBe(false);
    expect(trash.title).toBe('Supprimer');
  });

  it('is refused by the fake backend, alone or with everything, like the core', async () => {
    const backend = createMockBackend();
    const m = await backend.invoke<Meeting>('start_meeting', { title: 'Synthetic interview' });
    await expect(backend.invoke('delete_meeting', { id: m.id })).rejects.toBe('Arrêtez l’écoute avant de supprimer cette réunion.');
    await expect(backend.invoke('delete_all_data')).rejects.toBe('Arrêtez l’écoute avant de tout supprimer.');
    expect((await backend.invoke<MeetingDetail>('get_meeting', { id: m.id })).meeting.status).toBe('live');

    await backend.invoke('stop_meeting');
    await backend.invoke('delete_meeting', { id: m.id });
    await expect(backend.invoke('get_meeting', { id: m.id })).rejects.toBeDefined();
    await backend.invoke('delete_all_data');
  });
});
