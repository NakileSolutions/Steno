// D-002: choosing an agent whose file reads Sténo does not limit shows a warning, wherever it is
// chosen; Claude Code and the local AI show none. Which agents these are comes from the core.
// D-008: an agent that may write files despite the read-only settings (Antigravity) shows a second
// warning, and no other agent does.
import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AgentInfo, Settings } from '../types';
import { createMockBackend } from '../mock';
import AgentSection from '../../routes/settings/AgentSection.svelte';
import DiskReadWarning from '../components/DiskReadWarning.svelte';

const mocks = vi.hoisted(() => ({ detectAgents: vi.fn() }));
vi.mock('../api', () => ({
  isTauri: false,
  // Every other call answers nothing: the section only needs the detection.
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

// Made-up settings and agents from the fake backend.
const backend = createMockBackend();
const defaults = await backend.invoke<Settings>('get_settings');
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
  mocks.detectAgents.mockResolvedValue(agents);
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
});

const warnings = () => [...target.querySelectorAll('[data-disk-warning]')].map((e) => e.getAttribute('data-disk-warning'));
const writeWarnings = () => [...target.querySelectorAll('[data-write-warning]')].map((e) => e.getAttribute('data-write-warning'));

async function section(change: (a: Settings['agent']) => void) {
  // Reactive, as on the Settings page: a click on another agent updates the section.
  const settings = $state(structuredClone(defaults));
  settings.agent.provider = 'claude-code';
  settings.agent.quota_backup = '';
  for (const tier of Object.values(settings.agent.tiers)) tier.agent = '';
  change(settings.agent);
  component = mount(AgentSection, { target, props: { settings } });
  await settle();
}

describe('warning for an agent that can read the disk', () => {
  it.each(['codex', 'antigravity', 'grok', 'gemini', 'opencode', 'custom'])('shows for %s', async (agent) => {
    component = mount(DiskReadWarning, { target, props: { agent, agents } });
    await settle();
    expect(warnings()).toEqual([agent]);
    expect(target.textContent).toContain('cet agent peut lire les fichiers de votre ordinateur');
    expect(target.textContent).toContain('réunions confidentielles');
  });

  it.each(['claude-code', 'local', '', 'unknown'])('does not show for “%s”', async (agent) => {
    component = mount(DiskReadWarning, { target, props: { agent, agents } });
    await settle();
    expect(warnings()).toEqual([]);
  });

  it('follows the capability the core reports, not the agent’s name', async () => {
    const limited = agents.map((a) => (a.id === 'codex' ? { ...a, capabilities: { ...a.capabilities, reads_any_file: false } } : a));
    component = mount(DiskReadWarning, { target, props: { agent: 'codex', agents: limited } });
    await settle();
    expect(warnings()).toEqual([]);
  });
});

describe('warning for an agent that may write files (D-008)', () => {
  it('shows for Antigravity, in both languages of the sentence', async () => {
    component = mount(DiskReadWarning, { target, props: { agent: 'antigravity', agents } });
    await settle();
    expect(writeWarnings()).toEqual(['antigravity']);
    expect(target.textContent).toContain('Antigravity : cet agent peut écrire des fichiers sur votre ordinateur');
    expect(target.textContent).toContain('les réglages de lecture seule de Sténo ne l’en empêchent pas');
  });

  it.each(['codex', 'grok', 'claude-code', 'local', '', 'unknown'])('does not show for “%s”', async (agent) => {
    component = mount(DiskReadWarning, { target, props: { agent, agents } });
    await settle();
    expect(writeWarnings()).toEqual([]);
  });

  it('follows the capability the core reports, not the agent’s name', async () => {
    const limited = agents.map((a) => (a.id === 'antigravity' ? { ...a, capabilities: { ...a.capabilities, may_write_files: false } } : a));
    component = mount(DiskReadWarning, { target, props: { agent: 'antigravity', agents: limited } });
    await settle();
    expect(writeWarnings()).toEqual([]);
  });
});

describe('Settings → AI agent', () => {
  it('shows no warning with Claude Code everywhere', async () => {
    await section(() => {});
    expect(warnings()).toEqual([]);
    expect(writeWarnings()).toEqual([]);
  });

  it('shows the write warning once, for Antigravity as the default agent', async () => {
    await section((a) => (a.provider = 'antigravity'));
    expect(writeWarnings()).toEqual(['antigravity']);
    expect(warnings()).toEqual(['antigravity']);
  });

  it('warns once for the default agent, not again for the uses that follow it', async () => {
    await section((a) => (a.provider = 'codex'));
    expect(warnings()).toEqual(['codex']);
  });

  it('warns as soon as such an agent is selected, and stops when it no longer is', async () => {
    await section(() => {});
    const radio = (id: string) => target.querySelector<HTMLInputElement>(`input[name="agent"][value="${id}"]`)!;
    radio('grok').click();
    await settle();
    expect(warnings()).toEqual(['grok']);
    radio('claude-code').click();
    await settle();
    expect(warnings()).toEqual([]);
  });

  it('warns for an agent chosen for one use only', async () => {
    await section((a) => (a.tiers.search.agent = 'antigravity'));
    expect(warnings()).toEqual(['antigravity']);
  });

  it('warns for the quota backup agent', async () => {
    await section((a) => (a.quota_backup = 'codex'));
    expect(warnings()).toEqual(['codex']);
  });
});
