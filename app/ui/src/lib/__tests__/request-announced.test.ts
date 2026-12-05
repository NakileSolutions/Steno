import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Meeting, Request } from '../types';
import { live } from '../live.svelte';
import { router } from '../router.svelte';
import { projects } from '../projects.svelte';
import { setLang } from '../i18n.svelte';
import { requestAnnouncement } from '../format';
import Live from '../../routes/Live.svelte';
import Tray from '../../routes/Tray.svelte';
import Search from '../../routes/Search.svelte';

// Issue #289: an answer to a question (typed or spoken) arrives seconds later. Screen readers
// are told through a polite, visually hidden status region, without moving the focus.

const mocks = vi.hoisted(() => ({
  overrides: {} as Record<string, (...a: unknown[]) => unknown>,
  handlers: new Map<string, Set<(p: unknown) => void>>(),
}));
vi.mock('../api', () => ({
  isTauri: false,
  openMain: () => {},
  openExternal: () => {},
  api: new Proxy(
    {},
    {
      get: (_, k: string) =>
        mocks.overrides[k] ?? (async () => (k === 'getSettings' ? {} : k === 'liveState' || k === 'suggestProject' ? null : [])),
    },
  ),
  onEvent: (name: string, f: (p: unknown) => void) => {
    const set = mocks.handlers.get(name) ?? new Set();
    set.add(f);
    mocks.handlers.set(name, set);
    return () => set.delete(f);
  },
  onResync: () => () => {},
}));

const meeting: Meeting = {
  id: 'synthetic-meeting', title: 'Synthetic meeting', title_source: 'user',
  started_at: '2026-01-01T00:00:00Z', ended_at: null, status: 'live', confidential: false,
  agent_provider: null, correlation: 'off', call_app: null, project_id: null,
};
const req = (over: Partial<Request> = {}): Request => ({
  id: 'req-1', meeting_id: meeting.id, created_at: '2026-01-01T00:05:00Z', origin: 'voice', intent: 'search',
  query: 'cherche le ticket ZZ-42', context_seconds: 60, tier: 'search', status: 'queued', started_at: null,
  finished_at: null, error: null, summary: null, answer_md: null, tools_used: [], ...over,
});
const done = (over: Partial<Request> = {}) =>
  req({ status: 'done', summary: 'Un ticket **proche**, rien dans le code.', answer_md: 'Réponse longue.', ...over });

let component: ReturnType<typeof mount> | undefined;
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}
function emit(name: string, payload: unknown) {
  for (const f of mocks.handlers.get(name) ?? []) f(payload);
  flushSync();
}
const region = () => target.querySelector<HTMLElement>('[data-request-status]');

beforeEach(() => {
  setLang('fr');
  mocks.overrides = {};
  mocks.handlers.clear();
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
  vi.stubGlobal('requestAnimationFrame', () => 0);
  vi.stubGlobal('cancelAnimationFrame', () => {});
  Object.defineProperty(HTMLElement.prototype, 'scrollTo', { value: () => {}, configurable: true });
  target = document.createElement('div');
  document.body.appendChild(target);
  projects.list = [];
  projects.loaded = true;
});
afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target.remove();
  live.s = { ...live.s, meeting: null, state: 'idle' };
  setLang('fr');
  vi.unstubAllGlobals();
  Reflect.deleteProperty(HTMLElement.prototype, 'scrollTo');
});

describe('requestAnnouncement', () => {
  it('says nothing while the request waits or runs', () => {
    expect(requestAnnouncement(undefined, req())).toBeNull();
    expect(requestAnnouncement(req(), req({ status: 'running' }))).toBeNull();
  });

  it('gives the question and the short answer once the answer is ready', () => {
    expect(requestAnnouncement(req({ status: 'running' }), done())).toBe(
      'Réponse prête pour « cherche le ticket ZZ-42 » : Un ticket proche, rien dans le code.',
    );
    expect(requestAnnouncement(req({ status: 'running' }), done({ summary: null }))).toBe('Réponse prête : cherche le ticket ZZ-42');
  });

  it('says when the request failed or was refused', () => {
    expect(requestAnnouncement(req({ status: 'running' }), req({ status: 'error', error: 'boom' }))).toBe(
      'La demande a échoué : cherche le ticket ZZ-42',
    );
    expect(requestAnnouncement(undefined, req({ status: 'refused', error: 'lecture seule' }))).toBe(
      'Demande refusée : cherche le ticket ZZ-42',
    );
  });

  it('is in English when the interface is', () => {
    setLang('en');
    expect(requestAnnouncement(req({ status: 'running' }), done())).toBe(
      'Answer ready for “cherche le ticket ZZ-42”: Un ticket proche, rien dans le code.',
    );
    expect(requestAnnouncement(req(), done({ summary: null }))).toBe('Answer ready: cherche le ticket ZZ-42');
    expect(requestAnnouncement(req(), req({ status: 'error' }))).toBe('Request failed: cherche le ticket ZZ-42');
    expect(requestAnnouncement(undefined, req({ status: 'refused' }))).toBe('Request refused: cherche le ticket ZZ-42');
  });

  it('says nothing again for a request that had already finished, was cancelled, or stopped the listening', () => {
    expect(requestAnnouncement(done(), done({ summary: 'Autre résumé.' }))).toBeNull();
    expect(requestAnnouncement(req({ status: 'running' }), req({ status: 'cancelled' }))).toBeNull();
    expect(requestAnnouncement(undefined, done({ intent: 'stop', summary: 'Écoute arrêtée.' }))).toBeNull();
    expect(requestAnnouncement(req(), done({ intent: 'cancel' }))).toBeNull();
  });
});

describe('live screen', () => {
  async function open(requests: Request[] = []) {
    mocks.overrides.getMeeting = async () => ({ speakers: [], requests });
    live.s = { ...live.s, meeting, state: 'listening' };
    component = mount(Live, { target });
    await settle();
  }

  it('has an empty polite status region from the start, then announces the answer', async () => {
    await open();
    const r = region();
    expect(r).not.toBeNull();
    expect(r!.getAttribute('role')).toBe('status');
    expect(r!.classList.contains('sr-only')).toBe(true);
    expect(r!.textContent).toBe('');
    emit('steno://request', req());
    emit('steno://request', req({ status: 'running' }));
    expect(region()!.textContent).toBe('');
    const before = document.activeElement;
    emit('steno://request', done());
    expect(region()!.textContent).toBe('Réponse prête pour « cherche le ticket ZZ-42 » : Un ticket proche, rien dans le code.');
    expect(document.activeElement).toBe(before);
  });

  it('does not read out requests that were already finished when the screen opened', async () => {
    await open([done()]);
    expect(region()!.textContent).toBe('');
    emit('steno://request', done({ summary: 'Mis à jour.' }));
    expect(region()!.textContent).toBe('');
  });

  it('announces a failure', async () => {
    await open([req({ status: 'running' })]);
    emit('steno://request', req({ status: 'error', error: 'L’agent ne répond pas.' }));
    expect(region()!.textContent).toBe('La demande a échoué : cherche le ticket ZZ-42');
  });

  it('announces a typed question refused as soon as it is sent', async () => {
    mocks.overrides.ask = async (q: unknown) => req({ id: 'req-9', origin: 'text', query: String(q), status: 'refused', error: 'lecture seule' });
    await open();
    const input = target.querySelector<HTMLInputElement>('#live-ask')!;
    input.value = 'Poste ça';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    flushSync();
    target.querySelector<HTMLFormElement>('form.ask')!.requestSubmit();
    await settle();
    expect(region()!.textContent).toBe('Demande refusée : Poste ça');
  });
});

describe('menu bar panel', () => {
  it('announces an answer to one of the latest requests', async () => {
    mocks.overrides.recentRequests = async () => [req({ status: 'running' })];
    component = mount(Tray, { target });
    await settle();
    expect(region()!.getAttribute('role')).toBe('status');
    expect(region()!.textContent).toBe('');
    emit('steno://request', done());
    expect(region()!.textContent).toBe('Réponse prête pour « cherche le ticket ZZ-42 » : Un ticket proche, rien dans le code.');
  });

  it('announces a quick question refused as soon as it is sent', async () => {
    mocks.overrides.ask = async (q: unknown) => req({ id: 'req-9', origin: 'text', query: String(q), status: 'refused' });
    component = mount(Tray, { target });
    await settle();
    const input = target.querySelector<HTMLInputElement>('input[data-search]')!;
    input.value = 'Publie ça';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    flushSync();
    input.form!.requestSubmit();
    await settle();
    expect(region()!.textContent).toBe('Demande refusée : Publie ça');
  });
});

describe('search: "Demander à l’IA"', () => {
  it('announces the answer to the question asked', async () => {
    location.hash = '#/search';
    router.route = { path: '/search', parts: ['search'], query: {} };
    const asked = req({ id: 'req-h', meeting_id: null, intent: 'history', query: 'démo', status: 'queued' });
    mocks.overrides.askHistory = async () => asked;
    component = mount(Search, { target });
    await settle();
    expect(region()!.getAttribute('role')).toBe('status');
    const box = target.querySelector<HTMLInputElement>('input[data-search]')!;
    box.value = 'démo';
    box.dispatchEvent(new Event('input', { bubbles: true }));
    await settle();
    [...target.querySelectorAll('button')].find((b) => b.textContent?.includes('Demander à l’IA'))!.click();
    await settle();
    expect(region()!.textContent).toBe('');
    emit('steno://request', { ...asked, status: 'done', summary: 'Deux réunions trouvées.', answer_md: 'x' });
    expect(region()!.textContent).toBe('Réponse prête pour « démo » : Deux réunions trouvées.');
  });

  it('announces a question refused as soon as it is asked', async () => {
    location.hash = '#/search';
    router.route = { path: '/search', parts: ['search'], query: {} };
    mocks.overrides.askHistory = async (q: unknown) =>
      req({ id: 'req-r', meeting_id: null, intent: 'history', query: String(q), status: 'refused' });
    component = mount(Search, { target });
    await settle();
    const box = target.querySelector<HTMLInputElement>('input[data-search]')!;
    box.value = 'publie la démo';
    box.dispatchEvent(new Event('input', { bubbles: true }));
    await settle();
    [...target.querySelectorAll('button')].find((b) => b.textContent?.includes('Demander à l’IA'))!.click();
    await settle();
    expect(region()!.textContent).toBe('Demande refusée : publie la démo');
  });
});
