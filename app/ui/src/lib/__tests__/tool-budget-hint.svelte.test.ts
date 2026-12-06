import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Settings } from '../types';
import { defaultSettings } from '../mock-data';
import AgentSection from '../../routes/settings/AgentSection.svelte';
import CorrelationSection from '../../routes/settings/CorrelationSection.svelte';

vi.mock('../api', () => ({
  isTauri: false,
  openExternal: async () => {},
  // The sections only read lists and statuses: every call fails, as a missing backend would.
  api: new Proxy({}, { get: () => async () => Promise.reject(new Error('no backend')) }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

async function settle() {
  for (let i = 0; i < 4; i++) await tick();
  flushSync();
}

const HINT = 'Appliqué avec Claude Code seulement';
/** The correlation budget row's own hint, always read with the field (#300). */
const ROW_HINT = 'Appels d’outils au maximum par corrélation.';

/** Settings whose default agent is `provider`, with `search` as the agent of "Searches and correlation". */
function settingsWith(provider: string, search = ''): Settings {
  const s = defaultSettings();
  s.agent.provider = provider;
  s.agent.tiers.search.agent = search;
  return s;
}

describe('tool-call budget fields: hint when the agent does not enforce them', () => {
  let target: HTMLElement;
  let app: ReturnType<typeof mount> | null = null;

  beforeEach(() => {
    target = document.createElement('div');
    document.body.appendChild(target);
  });
  afterEach(() => {
    if (app) unmount(app);
    app = null;
    target.remove();
  });

  const describedBy = (input: HTMLInputElement) =>
    (input.getAttribute('aria-describedby') ?? '')
      .split(/\s+/)
      .filter(Boolean)
      .map((id) => document.getElementById(id)?.textContent?.trim())
      .filter(Boolean);

  async function liveBudget(settings: Settings) {
    const props = $state({ settings });
    app = mount(AgentSection, { target, props });
    await settle();
    const input = target.querySelector<HTMLInputElement>('#live-budget');
    expect(input?.labels?.[0]?.textContent?.trim()).toBe('Appels d’outils par demande');
    return input!;
  }

  async function correlationBudget(settings: Settings) {
    const props = $state({ settings });
    app = mount(CorrelationSection, { target, props });
    await settle();
    return target.querySelector<HTMLInputElement>('#budget')!;
  }

  it('live requests: no hint with Claude Code', async () => {
    const input = await liveBudget(settingsWith('claude-code'));
    expect(target.textContent).not.toContain(HINT);
    expect(describedBy(input)).toEqual([]);
  });

  it('live requests: hint when the default agent is another CLI', async () => {
    const input = await liveBudget(settingsWith('codex'));
    expect(describedBy(input)).toEqual([HINT]);
  });

  it('live requests: follows the agent chosen for searches, not the default one', async () => {
    expect(describedBy(await liveBudget(settingsWith('claude-code', 'opencode')))).toEqual([HINT]);
    unmount(app!);
    app = null;
    expect(describedBy(await liveBudget(settingsWith('gemini', 'claude-code')))).toEqual([]);
  });

  it('correlation: no hint with Claude Code', async () => {
    const input = await correlationBudget(settingsWith('claude-code'));
    expect(target.textContent).not.toContain(HINT);
    expect(describedBy(input)).toEqual([ROW_HINT]);
  });

  it('correlation: hint when searches go to another agent', async () => {
    expect(describedBy(await correlationBudget(settingsWith('claude-code', 'grok')))).toEqual([ROW_HINT, HINT]);
    unmount(app!);
    app = null;
    expect(describedBy(await correlationBudget(settingsWith('custom')))).toEqual([ROW_HINT, HINT]);
  });

  it('no hint when searches go to the local AI (it runs no search and no tool)', async () => {
    expect(describedBy(await correlationBudget(settingsWith('local')))).toEqual([ROW_HINT]);
  });
});
