import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Action, ProjectBrief as Brief, ProjectDetail } from '../types';
import { setLang } from '../i18n.svelte';
import { router } from '../router.svelte';
import ActionsPage from '../../routes/Actions.svelte';
import ProjectPage from '../../routes/ProjectDetail.svelte';
import ProjectBrief from '../components/ProjectBrief.svelte';

// Action owners are speaker labels as the core stores them (« Moi », « Eux-2 »): every screen shows
// them as the meeting's report does, translated, or with the name given to the speaker (issue #463).

const mocks = vi.hoisted(() => ({
  listActions: vi.fn(),
  getProject: vi.fn(),
  projectBrief: vi.fn(),
}));
vi.mock('../api', () => ({
  isTauri: true,
  openExternal: () => {},
  // Every other call answers an empty list (or nothing for the settings).
  api: new Proxy(
    {},
    {
      get: (_, k: string) =>
        k in mocks ? mocks[k as keyof typeof mocks] : async () => (k === 'getSettings' ? {} : k === 'liveState' ? null : []),
    },
  ),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const action = (id: number, owner: string | null, owner_display_name?: string): Action => ({
  id, meeting_id: 'synthetic-a', owner, text: `Tâche ${id}`, due: null, status: 'open',
  meeting_title: 'Revue Nova', meeting_started_at: '2026-11-24T10:00:00+01:00',
  ...(owner_display_name ? { owner_display_name } : {}),
});
const actions = [action(1, 'Moi'), action(2, 'Eux-2', 'Sacha'), action(3, 'Eux-3'), action(4, 'Léa')];

let components: ReturnType<typeof mount>[] = [];
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const owners = () => [...target.querySelectorAll('.owner')].map((e) => e.textContent?.trim());

beforeEach(() => {
  setLang('en');
  target = document.createElement('div');
  document.body.appendChild(target);
  mocks.listActions.mockResolvedValue(structuredClone(actions));
  mocks.getProject.mockResolvedValue({
    id: 7, name: 'Synthetic Nova', context: '', template: null, archived: false, created_at: '2026-11-01T09:00:00Z', updated_at: null,
    files: [], doc_chars: 0, doc_limit: 100_000, status: null, status_job: null, check_job: null,
  } as unknown as ProjectDetail);
  mocks.projectBrief.mockResolvedValue({ last_meeting: null, decisions: [], questions: '', actions: structuredClone(actions) } satisfies Brief);
});

afterEach(async () => {
  for (const c of components) await unmount(c);
  components = [];
  target.remove();
  setLang('fr');
});

describe('action owners', () => {
  it('Actions page: translated labels and speaker names, raw labels kept as filter values', async () => {
    components.push(mount(ActionsPage, { target }));
    await settle();
    expect(owners()).toEqual(['MMe', 'SSacha', 'SSpeaker 3', 'LLéa']);
    const options = [...target.querySelectorAll<HTMLOptionElement>('select[aria-label="Person"] option')].slice(1);
    expect(options.map((o) => [o.value, o.textContent])).toEqual([
      ['Eux-2', 'Speaker 2'],
      ['Eux-3', 'Speaker 3'],
      ['Léa', 'Léa'],
      ['Moi', 'Me'],
    ]);
  });

  it('project page: same owners as the meeting report', async () => {
    router.route = { path: '/projects/7', parts: ['projects', '7'], query: { tab: 'actions' } };
    components.push(mount(ProjectPage, { target, props: { id: 7 } }));
    await settle();
    expect(owners()).toEqual(['MMe', 'SSacha', 'SSpeaker 3', 'LLéa']);
  });

  it('project brief: same owners as the meeting report', async () => {
    components.push(mount(ProjectBrief, { target, props: { projectId: 7 } }));
    await settle();
    expect([...target.querySelectorAll('.items b')].map((e) => e.textContent)).toEqual(['Me', 'Sacha', 'Speaker 3', 'Léa']);
  });
});
