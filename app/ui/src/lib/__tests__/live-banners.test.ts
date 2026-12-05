import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting, ProjectSummary } from '../types';
import { live } from '../live.svelte';
import { prefs } from '../prefs.svelte';
import { consentReminder } from '../consentReminder.svelte';
import { projects } from '../projects.svelte';
import Live from '../../routes/Live.svelte';

vi.mock('../api', () => ({
  api: {
    getTranscript: async () => [],
    getMeeting: async () => ({ speakers: [], requests: [] }),
    listProjects: async () => [{ id: 3, name: 'Synthetic project' }],
    suggestProject: async () => 3,
  },
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const meeting: Meeting = {
  id: 'synthetic-meeting-a', title: 'Synthetic meeting', title_source: 'user',
  started_at: '2026-01-01T00:00:00Z', ended_at: null, status: 'live', confidential: false,
  agent_provider: null, correlation: 'off', call_app: null, project_id: null,
};
const CONSENT = 'Prévenez les participants que la réunion est transcrite.';
const SUGGESTION = 'Cette réunion fait-elle partie du projet « Synthetic project » ?';

let component: ReturnType<typeof mount> | undefined;
let target: HTMLElement;

/** Opens the Live screen, as `Shell` does each time the user comes back to it. */
async function open(m: Meeting = meeting) {
  live.s = { ...live.s, meeting: m, state: 'listening' };
  target = document.createElement('div');
  document.body.appendChild(target);
  component = mount(Live, { target });
  flushSync();
  await new Promise((r) => setTimeout(r, 0));
  await tick();
}

/** Leaves the Live screen (another section, or the window destroyed while hidden). */
async function close() {
  if (component) await unmount(component);
  component = undefined;
  target?.remove();
}

function click(label: string) {
  const button = target.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`);
  expect(button).not.toBeNull();
  button?.click();
  flushSync();
}

beforeEach(() => {
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
  vi.stubGlobal('requestAnimationFrame', () => 0);
  vi.stubGlobal('cancelAnimationFrame', () => {});
  Object.defineProperty(HTMLElement.prototype, 'scrollTo', { value: () => {}, configurable: true });
  prefs.consentReminder = true;
  projects.list = [{ id: 3, name: 'Synthetic project' } as ProjectSummary];
  localStorage.clear();
  consentReminder.dismissed = null;
});
afterEach(async () => {
  await close();
  live.s = { ...live.s, meeting: null, state: 'idle' };
  projects.list = [];
  localStorage.clear();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollTo');
});

describe('live banners', () => {
  it('the consent reminder stays hidden for the meeting once dismissed, and shows again for the next one', async () => {
    await open();
    expect(target.textContent).toContain(CONSENT);
    click('Masquer le rappel');
    expect(target.textContent).not.toContain(CONSENT);

    await close();
    await open();
    expect(target.textContent).not.toContain(CONSENT);

    await close();
    await open({ ...meeting, id: 'synthetic-meeting-b' });
    expect(target.textContent).toContain(CONSENT);
  });

  it('the project suggestion stays hidden for the meeting once dismissed, and shows again for the next one', async () => {
    await open();
    expect(target.textContent).toContain(SUGGESTION);
    click('Ignorer la suggestion de projet');
    expect(target.textContent).not.toContain(SUGGESTION);

    await close();
    await open();
    expect(target.textContent).not.toContain(SUGGESTION);

    await close();
    await open({ ...meeting, id: 'synthetic-meeting-b' });
    expect(target.textContent).toContain(SUGGESTION);
  });

  it('dismissing one banner leaves the other one shown', async () => {
    await open();
    click('Masquer le rappel');
    await close();
    await open();
    expect(target.textContent).toContain(SUGGESTION);
  });
});
