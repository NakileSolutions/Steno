import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Settings } from '../types';
import ReportsSection from '../../routes/settings/ReportsSection.svelte';

vi.mock('../api', () => ({
  isTauri: false,
  openExternal: async () => {},
  // The section only lists the report templates: every call answers an empty list.
  api: new Proxy({}, { get: () => async () => [] }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

async function settle() {
  for (let i = 0; i < 4; i++) await tick();
  flushSync();
}

const settingsWithDelay = (context_delay_s: number, auto_summary = true) =>
  ({ report: { default_template: 'standard', ask_context_on_stop: false, auto_summary, context_delay_s, templates: [] } }) as unknown as Settings;

describe('ReportsSection: delay before writing', () => {
  let target: HTMLElement;
  let app: ReturnType<typeof mount> | null = null;
  const select = () => target.querySelector<HTMLSelectElement>('#rep-delay')!;

  beforeEach(() => {
    target = document.createElement('div');
    document.body.appendChild(target);
  });
  afterEach(() => {
    if (app) unmount(app);
    app = null;
    target.remove();
  });

  it('shows a stored delay that is not a preset, without changing it', async () => {
    // Ten minutes, as a team settings file or an older version may set it (the core allows up to 600 s).
    const props = $state({ settings: settingsWithDelay(600) });
    app = mount(ReportsSection, { target, props });
    await settle();

    expect(select().selectedIndex).not.toBe(-1);
    expect(select().selectedOptions[0]?.textContent?.trim()).toBe('10 min');
    expect(props.settings.report.context_delay_s).toBe(600);
  });

  it('labels a delay in seconds and still saves a preset picked afterwards', async () => {
    const props = $state({ settings: settingsWithDelay(45) });
    app = mount(ReportsSection, { target, props });
    await settle();
    expect(select().selectedOptions[0]?.textContent?.trim()).toBe('45 s');

    select().value = '120';
    select().dispatchEvent(new Event('change'));
    await settle();
    expect(props.settings.report.context_delay_s).toBe(120);
  });

  it('adds no extra option when the delay is a preset', async () => {
    const props = $state({ settings: settingsWithDelay(60) });
    app = mount(ReportsSection, { target, props });
    await settle();
    expect(select().options).toHaveLength(6);
    expect(select().selectedOptions[0]?.textContent?.trim()).toBe('1 minute');
  });

  it('lists "do not write automatically" first, and switches between it and a delay', async () => {
    const props = $state({ settings: settingsWithDelay(60, false) });
    app = mount(ReportsSection, { target, props });
    await settle();
    expect(select().selectedIndex).toBe(0);
    expect(select().options[0]?.textContent?.trim()).toBe('Ne pas rédiger automatiquement');

    select().value = '0';
    select().dispatchEvent(new Event('change'));
    await settle();
    expect([props.settings.report.auto_summary, props.settings.report.context_delay_s]).toEqual([true, 0]);

    select().selectedIndex = 0;
    select().dispatchEvent(new Event('change'));
    await settle();
    expect(props.settings.report.auto_summary).toBe(false);
  });
});
