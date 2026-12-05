import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Action, ActionFilter, ProjectDetail } from '../types';
import { projects } from '../projects.svelte';
import { router } from '../router.svelte';
import Actions from '../../routes/Actions.svelte';
import ProjectPage from '../../routes/ProjectDetail.svelte';

// Ticking an action under the "À faire" filter removes its row: the keyboard focus goes on to the
// next action (or the previous one, or the filter) instead of falling to <body>, and the change is
// announced (issue #291).

const store = vi.hoisted(() => ({ actions: [] as Action[] }));
vi.mock('../api', () => ({
  isTauri: false,
  openExternal: () => {},
  api: new Proxy({}, {
    get: (_, k: string) => async (...args: unknown[]) => {
      if (k === 'listActions') {
        const f = (args[0] ?? {}) as ActionFilter;
        return store.actions.filter((a) => !f.status || a.status === f.status).map((a) => ({ ...a }));
      }
      if (k === 'setActionStatus') {
        const a = store.actions.find((x) => x.id === args[0]);
        if (a) a.status = args[1] as Action['status'];
        return null;
      }
      if (k === 'getProject') return project;
      if (k === 'getSettings') return {};
      if (k === 'projectBrief' || k === 'liveState') return null;
      return [];
    },
  }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const project = {
  id: 7, name: 'Synthetic Nova', context: '', template: null, archived: false, created_at: '2026-11-01T09:00:00Z', updated_at: null,
  files: [], doc_chars: 0, doc_limit: 100_000, status: null, status_job: null, check_job: null,
} as unknown as ProjectDetail;
const action = (id: number, text: string): Action => ({
  id, meeting_id: 'm-synthetic', owner: null, text, due: null, status: 'open', meeting_title: 'Point Orion', meeting_started_at: '2026-11-30T09:00:00+01:00',
});

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

async function settle(ms = 0) {
  await new Promise((r) => setTimeout(r, ms));
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const ticks = () => [...target.querySelectorAll<HTMLInputElement>('input.tick')];
const status = () => target.querySelector('[role="status"]')?.textContent?.trim();

/** Ticks a checkbox the way a keyboard user does: focused, then Space. */
function tickBox(box: HTMLInputElement) {
  box.focus();
  box.click();
}

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  store.actions = [action(1, 'Relancer le fournisseur'), action(2, 'Mettre à jour la maquette'), action(3, 'Envoyer le devis')];
  projects.list = [];
  projects.loaded = true;
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
});

const screens = {
  'the Decisions & actions page': { mount: () => mount(Actions, { target }), wait: 700 },
  'a project’s Actions tab': {
    mount: () => {
      router.route = { path: '/projects/7', parts: ['projects', '7'], query: { tab: 'actions' } };
      return mount(ProjectPage, { target, props: { id: 7 } });
    },
    wait: 0,
  },
};

for (const [name, screen] of Object.entries(screens)) {
  describe(`ticking an action on ${name}`, () => {
    it('moves the focus to the next action and says it is done', async () => {
      component = screen.mount();
      await settle();
      expect(ticks()).toHaveLength(3);

      tickBox(ticks()[0]);
      await settle(screen.wait);

      expect(ticks()).toHaveLength(2);
      expect(document.activeElement).toBe(ticks()[0]);
      expect(document.activeElement?.getAttribute('aria-label')).toBe('Fait : Mettre à jour la maquette');
      expect(status()).toBe('Action marquée comme faite.');
    });

    it('moves the focus to the previous action when the last one is ticked, then to the filter', async () => {
      component = screen.mount();
      await settle();

      tickBox(ticks()[2]);
      await settle(screen.wait);
      expect(document.activeElement?.getAttribute('aria-label')).toBe('Fait : Mettre à jour la maquette');

      tickBox(ticks()[1]);
      await settle(screen.wait);
      tickBox(ticks()[0]);
      await settle(screen.wait);
      expect(ticks()).toHaveLength(0);
      expect(document.activeElement).toBe(target.querySelector('select[aria-label="Statut"]'));
    });
  });
}
