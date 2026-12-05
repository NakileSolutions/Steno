import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AgentInfo, Connector, Settings } from '../types';
import { createMockBackend } from '../mock';
import { router } from '../router.svelte';
import { setLang } from '../i18n.svelte';
import { connectorStatus } from '../connectors';
import ConnectorsSection from '../../routes/settings/ConnectorsSection.svelte';
import Onboarding from '../../routes/Onboarding.svelte';

// Connector states come from the core as tokens (#476): every screen shows a translated label.

const mocks = vi.hoisted(() => ({
  getSettings: vi.fn(),
  detectAgents: vi.fn(),
  listRepos: vi.fn(),
  listConnectors: vi.fn(),
  refreshConnectors: vi.fn(),
  saveSettings: vi.fn(),
}));
vi.mock('../api', () => ({
  isTauri: false,
  // Every other call answers nothing: these screens only need these.
  api: new Proxy({}, { get: (_, k: string) => (k in mocks ? mocks[k as keyof typeof mocks] : async () => null) }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

const STATES = ['connected', 'needs_auth', 'pending', 'failed', 'configured', 'absent', 'unknown'];
const FR = ['Connecté', 'Connexion requise', 'Connexion en cours', 'En échec', 'Configuré', 'Introuvable', 'Inconnu'];
const EN = ['Connected', 'Sign-in required', 'Connecting', 'Failed', 'Configured', 'Not found', 'Unknown'];

const settings = await createMockBackend().invoke<Settings>('get_settings');
const connectors: Connector[] = [...STATES, 'rebooting'].map((status, i) => ({
  id: i + 1, provider: 'claude-code', name: `outil-${i + 1}`, status, detected_at: new Date().toISOString(),
  use_live: false, use_correlation: false, write_blockable: true,
}));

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
  for (const m of Object.values(mocks)) m.mockReset();
  mocks.getSettings.mockImplementation(async () => structuredClone(settings));
  mocks.detectAgents.mockResolvedValue([] as AgentInfo[]);
  mocks.listRepos.mockResolvedValue([]);
  mocks.listConnectors.mockResolvedValue(structuredClone(connectors));
  mocks.refreshConnectors.mockResolvedValue(structuredClone(connectors));
  mocks.saveSettings.mockImplementation(async (s: Settings) => s);
});

afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
  setLang('fr');
});

describe('connectorStatus', () => {
  it('labels every state the core sends, in French and in English', () => {
    expect(STATES.map((s) => connectorStatus(s).label)).toEqual(FR);
    setLang('en');
    expect(STATES.map((s) => connectorStatus(s).label)).toEqual(EN);
  });

  it('only marks a connected connector as working', () => {
    expect(STATES.filter((s) => connectorStatus(s).ok)).toEqual(['connected']);
  });

  it('tells what to do when the connector needs a sign-in or is no longer declared', () => {
    expect(connectorStatus('needs_auth').hint).toBe('Connectez-vous à ce connecteur dans votre agent.');
    expect(connectorStatus('absent').hint).toBe('L’agent ne déclare plus ce connecteur.');
    expect(connectorStatus('connected').hint).toBe('');
  });

  it('falls back to a generic label that keeps an unknown token', () => {
    expect(connectorStatus('rebooting')).toEqual({ label: 'Inconnu (rebooting)', hint: '', ok: false });
    expect(connectorStatus('').label).toBe('Inconnu');
    expect(connectorStatus('toString').label).toBe('Inconnu (toString)');
    expect(connectorStatus(' Connected ').label).toBe('Connecté');
  });
});

describe('connector states on screen', () => {
  it('Settings → Connectors shows the labels and the hints, never the tokens', async () => {
    component = mount(ConnectorsSection, { target, props: { provider: 'claude-code' } });
    await settle();

    const cells = [...target.querySelectorAll('tbody tr')].map((r) => r.querySelectorAll('td')[1]?.textContent ?? '');
    expect(cells.map((c) => c.split(' · ')[0].trim())).toEqual([...FR, 'Inconnu (rebooting)']);
    const text = target.querySelector('tbody')?.textContent ?? '';
    expect(text).toContain('Connectez-vous à ce connecteur dans votre agent.');
    expect(text).toContain('L’agent ne déclare plus ce connecteur.');
    expect(text).not.toMatch(/needs_auth|absent/);
    expect(target.querySelectorAll('.sdot.on')).toHaveLength(1);
  });

  it('the first-launch assistant shows the same labels', async () => {
    location.hash = '#/onboarding';
    router.route = { path: '/onboarding', parts: ['onboarding'], query: {} };
    component = mount(Onboarding, { target });
    await settle();
    // Permissions, agent, repositories, then connectors.
    for (let i = 0; i < 3; i++) {
      [...target.querySelectorAll('button')].find((b) => b.textContent?.trim() === 'Suivant')!.click();
      await settle();
    }

    expect(target.querySelector('main h1')?.textContent?.trim()).toBe('Connecteurs');
    const labels = [...target.querySelectorAll('.repos li .faint.small')].map((s) => s.textContent?.trim());
    expect(labels).toEqual([...FR, 'Inconnu (rebooting)']);
  });
});
