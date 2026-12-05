import { flushSync, mount, tick, unmount, type Component } from 'svelte';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { defaultSettings } from '../mock-data';
import type { Settings } from '../types';
import AgentSection from '../../routes/settings/AgentSection.svelte';
import AudioSection from '../../routes/settings/AudioSection.svelte';
import CorrelationSection from '../../routes/settings/CorrelationSection.svelte';
import ImportSection from '../../routes/settings/ImportSection.svelte';
import PrivacySection from '../../routes/settings/PrivacySection.svelte';
import ProfileSection from '../../routes/settings/ProfileSection.svelte';
import ReportsSection from '../../routes/settings/ReportsSection.svelte';
import UpdatesSection from '../../routes/settings/UpdatesSection.svelte';
import VoiceSection from '../../routes/settings/VoiceSection.svelte';

// Settings rows (issue #300): a row's title and hint reach screen readers with its controls.
// A title that is not the label of one field names the group of the row's controls, and the hint
// describes it; a title that labels a field is the field's whole name, and the hint describes it.
// Runs on the fake backend (no `vi.mock` of the API).

const SECTIONS: [string, Component<{ settings: Settings }>][] = [
  ['Agent', AgentSection as Component<{ settings: Settings }>],
  ['Audio', AudioSection as Component<{ settings: Settings }>],
  ['Correlation', CorrelationSection as Component<{ settings: Settings }>],
  ['Import', ImportSection as unknown as Component<{ settings: Settings }>],
  ['Privacy', PrivacySection as Component<{ settings: Settings }>],
  ['Profile', ProfileSection as Component<{ settings: Settings }>],
  ['Reports', ReportsSection as Component<{ settings: Settings }>],
  ['Updates', UpdatesSection as Component<{ settings: Settings }>],
  ['Voice', VoiceSection as Component<{ settings: Settings }>],
];

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
});
afterEach(async () => {
  if (component) await unmount(component);
  component = null;
  target.remove();
});

async function show(section: Component<{ settings: Settings }>) {
  // ImportSection also takes these two.
  const props = { settings: defaultSettings(), onimported: () => {}, dirty: false };
  component = mount(section, { target, props });
  for (let i = 0; i < 6; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const textOf = (ids: string | null) =>
  (ids ?? '').split(/\s+/).filter(Boolean).map((id) => document.getElementById(id)?.textContent?.trim() ?? `<missing #${id}>`);
const titleOf = (row: Element) => {
  const label = row.querySelector(':scope > .field-label');
  const hint = label?.querySelector('.hint')?.textContent ?? '';
  return (label?.textContent ?? '').replace(hint, '').trim();
};

describe('Settings rows tie their title and hint to their controls', () => {
  for (const [name, section] of SECTIONS) {
    it(`${name}`, async () => {
      await show(section);
      const rows = [...target.querySelectorAll('.field')];
      expect(rows.length).toBeGreaterThan(0);
      for (const row of rows) {
        const title = titleOf(row);
        const hint = row.querySelector(':scope > .field-label .hint')?.textContent?.trim();
        const forId = row.querySelector(':scope > .field-label label[for]')?.getAttribute('for');
        if (forId) {
          // The label is the title alone; the hint describes the field.
          expect(row.querySelector(`label[for="${forId}"]`)?.textContent?.trim(), title).toBe(title);
          if (hint) expect(textOf(document.getElementById(forId)!.getAttribute('aria-describedby')), title).toContain(hint);
        } else {
          const body = row.querySelector(':scope > .field-body')!;
          expect(['group', 'radiogroup'], title).toContain(body.getAttribute('role'));
          const named = body.getAttribute('aria-label') ?? textOf(body.getAttribute('aria-labelledby')).join(' ');
          expect(named, title).toContain(title.split(' ')[0]);
          if (hint) expect(textOf(body.getAttribute('aria-describedby')), title).toEqual([hint]);
        }
      }
    });
  }

  it('names "Conserver indéfiniment" within "Transcriptions", not within the audio row', async () => {
    await show(PrivacySection as Component<{ settings: Settings }>);
    const toggle = [...target.querySelectorAll('label.toggle')].find((l) => l.textContent?.includes('Conserver indéfiniment'));
    const group = toggle?.closest('[role="group"]');
    expect(textOf(group?.getAttribute('aria-labelledby') ?? null)).toEqual(['Transcriptions']);
  });

  it('reads the format of the global shortcuts with their fields', async () => {
    await show(AudioSection as Component<{ settings: Settings }>);
    const row = [...target.querySelectorAll('.field')].find((r) => titleOf(r) === 'Raccourcis globaux')!;
    const body = row.querySelector('.field-body')!;
    expect(textOf(body.getAttribute('aria-describedby')).join(' ')).toMatch(/Ctrl\+Alt\+S/);
  });
});
