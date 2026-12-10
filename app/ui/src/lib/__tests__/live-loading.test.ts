import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { LiveState } from '../types';
import { initLive, live } from '../live.svelte';
import Live from '../../routes/Live.svelte';

const mocks = vi.hoisted(() => ({ liveState: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  // Every other call answers nothing: the idle screen only needs the live state.
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const idle = (call: LiveState['call']): LiveState => ({
  state: 'idle',
  meeting: null,
  levels: { me: -90, them: -90 },
  aside: false,
  mic_muted: false,
  sidecar: 'running',
  last_error: null,
  pending_requests: 0,
  call,
  keep_audio: false,
});
const noCall = { active: false, app: null, app_name: null, title: null };
const teamsCall = { active: true, app: 'teams', app_name: 'Microsoft Teams', title: 'Point hebdo Atelier' };

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;
const initial = { s: JSON.parse(JSON.stringify(live.s)) as LiveState, ready: live.ready };

async function settle() {
  for (let i = 0; i < 4; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const titleField = () => target.querySelector('input[aria-label="Titre de la réunion"]');
const text = () => target.textContent ?? '';

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  live.s = structuredClone(initial.s);
  live.ready = initial.ready;
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
});

describe('Live screen before the live state is known', () => {
  it('does not offer a title field that disappears once a detected call arrives', async () => {
    component = mount(Live, { target });
    await settle();

    // Not read yet: neither "not listening" with its form, nor a call offer.
    expect(titleField()).toBeNull();
    expect(text()).not.toContain('Sténo n’écoute pas');

    live.s = idle(teamsCall);
    live.ready = true;
    await settle();

    expect(text()).toContain('Appel Teams détecté');
    expect(titleField()).toBeNull();
  });

  it('shows the title field once the state says nothing is going on', async () => {
    component = mount(Live, { target });
    live.s = idle(noCall);
    live.ready = true;
    await settle();

    expect(text()).toContain('Sténo n’écoute pas');
    expect(titleField()).not.toBeNull();
  });

  it('still shows the idle screen when the live state cannot be read', async () => {
    mocks.liveState.mockRejectedValue(new Error('core not reachable'));
    initLive();
    component = mount(Live, { target });
    await settle();

    expect(live.ready).toBe(true);
    expect(titleField()).not.toBeNull();
  });
});
