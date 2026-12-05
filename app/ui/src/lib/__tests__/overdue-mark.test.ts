import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Action, ProjectBrief as Brief, ProjectDetail } from '../types';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import { i18n } from '../i18n.svelte';
import Actions from '../../routes/Actions.svelte';
import ProjectPage from '../../routes/ProjectDetail.svelte';
import ProjectBrief from '../components/ProjectBrief.svelte';

// An overdue due date is told by more than its colour (issue #292, WCAG 1.4.1): an icon, and
// words a screen reader reads before the date, on every list of actions.

const mocks = vi.hoisted(() => ({ listActions: vi.fn(), getProject: vi.fn(), projectBrief: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  fileBase64: async () => '',
  openExternal: () => {},
  // Every other call answers an empty list (or nothing for the settings and live state).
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

const action = (id: number, text: string, due: string | null): Action => ({
  id, meeting_id: 'synthetic-a', owner: null, text, due, status: 'open', meeting_title: 'Revue Nova',
});
const late = action(1, 'Envoyer le devis à Atelier Nord', '2020-01-15');
const onTime = action(2, 'Relire la maquette Orion', '2099-06-01');

let components: ReturnType<typeof mount>[] = [];
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

/** The due date shown in the row of the action `text`. */
const due = (text: string) =>
  [...target.querySelectorAll('li')].find((li) => li.textContent?.includes(text))?.querySelector<HTMLElement>('.due');

function expectMarked(text: string, words = 'En retard :') {
  const chip = due(text);
  expect(chip?.querySelector('.sr-only')?.textContent).toBe(words);
  expect(chip?.querySelector('svg.icon')).not.toBeNull();
}
function expectUnmarked(text: string) {
  const chip = due(text);
  expect(chip).not.toBeNull();
  expect(chip?.querySelector('.sr-only')).toBeNull();
  expect(chip?.querySelector('svg.icon')).toBeNull();
}

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  for (const m of Object.values(mocks)) m.mockReset();
  mocks.listActions.mockResolvedValue([late, onTime]);
  mocks.getProject.mockResolvedValue({
    id: 7, name: 'Synthetic Nova', context: '', template: null, archived: false, created_at: '2026-11-01T09:00:00Z', updated_at: null,
    files: [], doc_chars: 0, doc_limit: 100_000, status: null, status_job: null, check_job: null,
  } as unknown as ProjectDetail);
  mocks.projectBrief.mockResolvedValue({ last_meeting: null, decisions: [], questions: '', actions: [late, onTime] } satisfies Brief);
  projects.list = [];
  projects.loaded = true;
});

afterEach(async () => {
  for (const c of components) await unmount(c);
  components = [];
  target.remove();
  i18n.lang = 'fr';
});

describe('an overdue due date', () => {
  it('is marked on the Actions page, and only for the late action', async () => {
    router.route = { path: '/actions', parts: ['actions'], query: {} };
    components.push(mount(Actions, { target }));
    await settle();

    expectMarked(late.text);
    expectUnmarked(onTime.text);
  });

  it('is marked on the actions tab of a project', async () => {
    router.route = { path: '/projects/7', parts: ['projects', '7'], query: { tab: 'actions' } };
    components.push(mount(ProjectPage, { target, props: { id: 7 } }));
    await settle();

    expectMarked(late.text);
    expectUnmarked(onTime.text);
  });

  it('is marked in the pre-meeting brief of a project', async () => {
    components.push(mount(ProjectBrief, { target, props: { projectId: 7 } }));
    await settle();

    expectMarked(late.text);
    expectUnmarked(onTime.text);
  });

  it('is read in English in the English interface', async () => {
    i18n.lang = 'en';
    components.push(mount(ProjectBrief, { target, props: { projectId: 7 } }));
    await settle();

    expectMarked(late.text, 'Overdue:');
  });
});
