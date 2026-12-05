import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ProjectSuggestion, ProjectSummary } from '../types';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import { toasts } from '../ui.svelte';
import SuggestionDialog from '../components/SuggestionDialog.svelte';

const mocks = vi.hoisted(() => ({
  createProject: vi.fn(),
  setMeetingsProject: vi.fn(),
  listProjects: vi.fn(),
}));
vi.mock('../api', () => ({
  isTauri: false,
  fileBase64: async () => '',
  // Every other call answers nothing: the dialog only needs the ones above.
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const project = (id: number, name: string): ProjectSummary =>
  ({ id, name, archived: false, meeting_count: 0, open_actions: 0, last_meeting_at: null, next_meeting_at: null }) as ProjectSummary;

const SUGGESTION: ProjectSuggestion = {
  key: 'revue nova',
  name: 'Revue Nova',
  project_id: null,
  meetings: [
    { id: 'synthetic-a', title: 'Revue Nova', started_at: '2026-11-24T10:00:00+01:00' },
    { id: 'synthetic-b', title: 'Revue Nova', started_at: '2026-11-17T10:00:00+01:00' },
  ],
};

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

/** Lets the pending promises (API answers) settle, then updates the DOM. */
async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const form = () => target.querySelector('form');
const submit = async () => {
  form()?.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
  await settle();
};

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  router.route = { path: '/projects', parts: ['projects'], query: {} };
  // jsdom has no modal dialogs.
  HTMLDialogElement.prototype.showModal = function (this: HTMLDialogElement) {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function (this: HTMLDialogElement) {
    this.open = false;
  };
  for (const m of Object.values(mocks)) m.mockReset();
  projects.list = [];
  toasts.list = [];
});

afterEach(() => {
  if (component) unmount(component);
  component = null;
  target.remove();
});

describe('suggested project dialog', () => {
  it('reuses the project it already created when attaching the meetings is retried', async () => {
    const created = project(41, 'Revue Nova');
    let list: ProjectSummary[] = [];
    mocks.createProject.mockImplementation(async () => {
      list = [created];
      return created;
    });
    mocks.listProjects.mockImplementation(async () => list.map((p) => ({ ...p })));
    mocks.setMeetingsProject.mockRejectedValueOnce(new Error('réunion introuvable')).mockResolvedValueOnce(2);
    const ondone = vi.fn();
    component = mount(SuggestionDialog, { target, props: { suggestion: { ...SUGGESTION }, ondone } });
    await settle();

    await submit();
    expect(mocks.createProject).toHaveBeenCalledTimes(1);
    expect(mocks.setMeetingsProject).toHaveBeenCalledTimes(1);
    expect(ondone).not.toHaveBeenCalled();
    // The project exists now: it shows in the list and the dialog offers to add to it.
    expect(projects.list.map((p) => p.id)).toEqual([41]);
    expect(target.querySelector('#sugg-title')?.textContent).toContain('Revue Nova');
    expect(target.querySelector('input[aria-label="Nom du projet"]')).toBeNull();

    await submit();
    expect(mocks.createProject).toHaveBeenCalledTimes(1);
    expect(mocks.setMeetingsProject).toHaveBeenCalledTimes(2);
    expect(mocks.setMeetingsProject).toHaveBeenLastCalledWith(['synthetic-a', 'synthetic-b'], 41);
    expect(ondone).toHaveBeenCalledTimes(1);
  });

  it('creates a new project for the next suggestion opened in the same dialog', async () => {
    let next = 50;
    mocks.createProject.mockImplementation(async (name: string) => project(next++, name));
    mocks.listProjects.mockResolvedValue([]);
    mocks.setMeetingsProject.mockRejectedValueOnce(new Error('réunion introuvable')).mockResolvedValue(2);
    const props: { suggestion: ProjectSuggestion | null } = $state({ suggestion: { ...SUGGESTION } });
    component = mount(SuggestionDialog, { target, props });
    await settle();
    await submit();
    expect(mocks.createProject).toHaveBeenCalledTimes(1);

    // Cancelled after the failure, then another suggestion is reviewed.
    props.suggestion = null;
    await settle();
    props.suggestion = { ...SUGGESTION, key: 'point orion', name: 'Point Orion' };
    await settle();
    await submit();
    expect(mocks.createProject).toHaveBeenCalledTimes(2);
    expect(mocks.createProject).toHaveBeenLastCalledWith('Point Orion');
    expect(mocks.setMeetingsProject).toHaveBeenLastCalledWith(['synthetic-a', 'synthetic-b'], 51);
  });
});
