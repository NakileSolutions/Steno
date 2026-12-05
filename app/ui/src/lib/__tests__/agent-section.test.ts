import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AgentInfo, Settings } from '../types';
import { createMockBackend } from '../mock';
import AgentSection from '../../routes/settings/AgentSection.svelte';

const mocks = vi.hoisted(() => ({ detectAgents: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  // Every other call answers nothing: the agent list only needs the detection.
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

// Made-up settings and agents from the fake backend.
const backend = createMockBackend();
const settings = await backend.invoke<Settings>('get_settings');
const agents = await backend.invoke<AgentInfo[]>('detect_agents');

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

async function settle() {
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
});

describe('Settings → AI agent with an agent CLI that does not start', () => {
  it('shows its error and an error badge, not a version and “Installé”', async () => {
    const error = '« claude --version » a échoué : Error: Cannot find module x';
    mocks.detectAgents.mockResolvedValue(agents.map((a) => (a.id === 'claude-code' ? { ...a, version: null, error } : a)));
    component = mount(AgentSection, { target, props: { settings: structuredClone(settings) } });
    await settle();

    const row = (id: string) => target.querySelector(`label.agent[data-agent="${id}"]`)!;
    expect(row('claude-code').textContent).toContain(error);
    expect(row('claude-code').textContent).not.toContain('Installé');
    expect(row('claude-code').querySelector('.badge.err')?.textContent).toBe('Erreur');
    expect(row('codex').textContent).toContain('Installé');
    expect(row('codex').querySelector('.badge.err')).toBeNull();
  });
});
