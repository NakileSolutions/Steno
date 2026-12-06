import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import AgentPicker, { type AgentOption } from '../components/AgentPicker.svelte';

const options: AgentOption[] = [
  { value: '', label: 'Agent par défaut', logo: 'claude' },
  { value: 'codex', label: 'Codex', logo: 'codex', tag: 'non installé' },
];

let component: ReturnType<typeof mount> | null = null;
let target: HTMLElement;

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
});
afterEach(() => {
  if (component) unmount(component);
  component = null;
  target.remove();
});

const pickerName = (value: string) => {
  component = mount(AgentPicker, { target, props: { value, options, label: 'Agent', onchange: () => {} } });
  flushSync();
  return target.querySelector('button[aria-haspopup="listbox"]')?.getAttribute('aria-label');
};

describe('AgentPicker button name (issue #301)', () => {
  it('includes the warning shown next to the selected agent', () => {
    expect(pickerName('codex')).toBe('Agent : Codex (non installé)');
  });

  it('is the label and the agent alone when there is no warning', () => {
    expect(pickerName('')).toBe('Agent : Agent par défaut');
  });
});
