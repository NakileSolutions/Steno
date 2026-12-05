import { flushSync, mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Request } from '../types';
import RequestCard from '../components/RequestCard.svelte';

vi.mock('../api', () => ({
  isTauri: false,
  openExternal: async () => {},
  api: new Proxy({}, { get: () => async () => null }),
  onEvent: () => () => {},
  onResync: () => () => {},
}));

function request(): Request {
  return {
    id: 'req-synthetic-1', meeting_id: 'synthetic-nova', created_at: '2026-11-24T10:05:00+01:00', origin: 'voice',
    intent: 'search', query: 'Où en est le ticket NOVA-12 ?', context_seconds: 30, tier: 'search', status: 'done',
    started_at: '2026-11-24T10:05:01+01:00', finished_at: '2026-11-24T10:05:09+01:00', error: null,
    summary: 'Le ticket NOVA-12 est en revue.', answer_md: 'TL;DR: Le ticket NOVA-12 est en revue.\n\nRelu par Paulin hier.',
    tools_used: [],
  };
}

async function settle() {
  for (let i = 0; i < 4; i++) await tick();
  flushSync();
}

describe('RequestCard: compact answer disclosure', () => {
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

  it('keeps the button focused and toggles it instead of removing it', async () => {
    app = mount(RequestCard, { target, props: { req: request(), compact: true } });
    await settle();

    const btn = target.querySelector<HTMLButtonElement>('button[aria-expanded]')!;
    expect(btn.textContent).toContain('Afficher la réponse');
    expect(btn.getAttribute('aria-expanded')).toBe('false');
    expect(btn.hasAttribute('aria-controls')).toBe(false);
    expect(target.querySelector('.answer')).toBeNull();

    btn.focus();
    btn.click();
    await settle();

    // Same element, still in the document and focused: the next Tab goes into the answer.
    expect(btn.isConnected).toBe(true);
    expect(document.activeElement).toBe(btn);
    expect(btn.getAttribute('aria-expanded')).toBe('true');
    expect(btn.textContent).toContain('Masquer la réponse');
    const answer = target.querySelector('.answer')!;
    expect(answer.textContent).toContain('Relu par Paulin hier.');
    expect(btn.getAttribute('aria-controls')).toBe(answer.id);
    expect(answer.id).not.toBe('');

    btn.click();
    await settle();
    expect(document.activeElement).toBe(btn);
    expect(btn.getAttribute('aria-expanded')).toBe('false');
    expect(btn.textContent).toContain('Afficher la réponse');
    expect(target.querySelector('.answer')).toBeNull();
  });
});
