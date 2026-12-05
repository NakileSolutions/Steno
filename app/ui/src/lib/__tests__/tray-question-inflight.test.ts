import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Request } from '../types';
import { projects } from '../projects.svelte';
import { toasts } from '../ui.svelte';
import Tray from '../../routes/Tray.svelte';

// The menu bar panel sends a question once, however many times Enter is pressed before the core
// answers (issue #414): each call queues an agent run.

const mocks = vi.hoisted(() => ({ ask: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  openMain: () => {},
  openExternal: () => {},
  // Every other call answers an empty list (or nothing for single objects).
  api: new Proxy(
    {},
    {
      get: (_, k: string) =>
        k in mocks ? mocks[k as keyof typeof mocks] : async () => (['suggestProject', 'liveState'].includes(k) ? null : []),
    },
  ),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const QUESTION = 'Quelle est l’échéance de la migration Orion ?';
const request = (query: string): Request => ({
  id: 'synthetic-request', meeting_id: null, created_at: '2026-01-01T00:01:00Z', origin: 'text', intent: 'search',
  query, context_seconds: null, tier: 'quick', status: 'queued', started_at: null, finished_at: null, error: null,
  summary: null, answer_md: null, tools_used: [],
});

/** A call held open until the test settles it. */
type Pending = { resolve: (r: Request) => void; reject: (e: unknown) => void };
let pending: Pending[] = [];
const held = () => new Promise<Request>((resolve, reject) => pending.push({ resolve, reject }));

let component: ReturnType<typeof mount> | undefined;
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const form = () => target.querySelector<HTMLFormElement>('form.ask')!;
const input = () => form().querySelector<HTMLInputElement>('input')!;
// Enter in the box submits the form.
const send = () => form().requestSubmit();

async function ready() {
  component = mount(Tray, { target });
  await settle();
  input().value = QUESTION;
  input().dispatchEvent(new Event('input', { bubbles: true }));
  flushSync();
  expect(input().readOnly).toBe(false);
}

beforeEach(() => {
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
  target = document.createElement('div');
  document.body.appendChild(target);
  pending = [];
  mocks.ask.mockReset();
  mocks.ask.mockImplementation(held);
  toasts.list = [];
  projects.list = [];
  projects.loaded = true;
});

afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target.remove();
  vi.unstubAllGlobals();
});

describe('a question in the menu bar panel', () => {
  it('is sent once when Enter is pressed twice before the core answers', async () => {
    await ready();
    send();
    send();
    await settle();
    expect(mocks.ask).toHaveBeenCalledTimes(1);
    // The text being sent cannot be edited meanwhile, but the box keeps the focus.
    expect(input().readOnly).toBe(true);
    expect(input().disabled).toBe(false);

    pending[0].resolve(request(QUESTION));
    await settle();
    expect(input().value).toBe('');
    expect(input().readOnly).toBe(false);
  });

  it('can be sent again after an error, with the question kept', async () => {
    await ready();
    send();
    await settle();
    expect(input().readOnly).toBe(true);

    pending[0].reject(new Error('core unreachable'));
    await settle();
    expect(input().value).toBe(QUESTION);
    expect(input().readOnly).toBe(false);
    expect(toasts.list).toHaveLength(1);

    send();
    await settle();
    expect(mocks.ask).toHaveBeenCalledTimes(2);
  });
});
