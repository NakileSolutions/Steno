import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { confirmDialog, dialogs, promptDialog } from '../ui.svelte';
import Dialogs from '../components/Dialogs.svelte';

// The shared confirm / prompt dialog exposes its message to assistive tech, not only its title:
// focus lands on a button, so a screen reader would otherwise skip what is about to be lost (#294).

vi.mock('../api', () => ({
  isTauri: false,
  api: new Proxy({}, { get: () => async () => null }),
  onEvent: () => () => {},
  onResync: () => () => {},
  openExternal: () => {},
}));

let target: HTMLElement;
let component: ReturnType<typeof mount> | null = null;

async function settle() {
  for (let i = 0; i < 3; i++) {
    await new Promise((r) => setTimeout(r, 0));
    flushSync();
  }
  await tick();
}

const dialog = () => target.querySelector<HTMLDialogElement>('dialog[open]');
/** Text of the elements an `aria-labelledby` / `aria-describedby` attribute points at. */
function referenced(el: Element, attr: string): string | null {
  const ids = el.getAttribute(attr);
  if (!ids) return null;
  return ids
    .split(/\s+/)
    .map((id) => document.getElementById(id)?.textContent?.trim() ?? '')
    .join(' ');
}

beforeEach(() => {
  target = document.createElement('div');
  document.body.appendChild(target);
  // jsdom has no modal dialogs.
  HTMLDialogElement.prototype.showModal = function (this: HTMLDialogElement) {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function (this: HTMLDialogElement) {
    this.open = false;
  };
  dialogs.current = null;
  component = mount(Dialogs, { target });
});

afterEach(async () => {
  dialogs.current = null;
  if (component) await unmount(component);
  component = null;
  target.remove();
});

describe('shared dialog accessible name and description', () => {
  it('describes a confirmation by its message', async () => {
    void confirmDialog({
      title: 'Supprimer cette réunion ?',
      message: '« Point hebdo Nova » : transcription, compte rendu, demandes et notes seront supprimés définitivement.',
      danger: true,
    });
    await settle();
    const dlg = dialog()!;
    expect(dlg).not.toBeNull();
    expect(referenced(dlg, 'aria-labelledby')).toBe('Supprimer cette réunion ?');
    expect(referenced(dlg, 'aria-describedby')).toBe(
      '« Point hebdo Nova » : transcription, compte rendu, demandes et notes seront supprimés définitivement.',
    );
  });

  it('has no description when there is no message', async () => {
    void promptDialog({ title: 'Renommer', value: 'Point hebdo Nova' });
    await settle();
    const dlg = dialog()!;
    expect(dlg).not.toBeNull();
    expect(referenced(dlg, 'aria-labelledby')).toBe('Renommer');
    expect(dlg.hasAttribute('aria-describedby')).toBe(false);
  });
});
