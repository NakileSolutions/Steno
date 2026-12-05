import { describe, expect, it, vi } from 'vitest';
import { api } from '../api';
import { clearOpened, forgetOpened, initOpened, markOpened, opened } from '../opened.svelte';

// The meetings remembered for the palette's "Récemment ouvert" (#427): their ids hold the date
// and the title, so a deleted meeting must not stay in `localStorage`. Against the fake backend
// (`mock.ts`).

const KEY = 'steno.palette.recent';
// Left by an earlier version: a meeting deleted since, and a value that cannot be a meeting id.
vi.hoisted(() => {
  localStorage.setItem('steno.palette.recent', JSON.stringify(['2025-03-04-0930-revue-orion', '../hors-liste']));
});

const stored = () => JSON.parse(localStorage.getItem(KEY) ?? '[]') as string[];

describe('opened meetings', () => {
  it('forgets, once started, the meetings that no longer exist, and keeps the others', async () => {
    const [kept] = await api.listMeetings({ planned: false, limit: 1 });
    markOpened(kept.id);
    expect(stored()).toContain('2025-03-04-0930-revue-orion');

    initOpened();
    await vi.waitFor(() => expect(opened.ids).toEqual([kept.id]));
    expect(stored()).toEqual([kept.id]);
  });

  it('forgets a meeting once it is deleted, wherever the deletion comes from', async () => {
    const [a, b] = await api.listMeetings({ planned: false, limit: 2 });
    markOpened(a.id);
    markOpened(b.id);

    // Deleted through the core, not by this screen: only `steno://meetings` tells.
    await api.deleteMeeting(a.id);
    await vi.waitFor(() => expect(opened.ids).not.toContain(a.id));
    expect(opened.ids).toContain(b.id);
    expect(stored()).not.toContain(a.id);
    expect(stored()).toContain(b.id);
  });

  it('forgets given meetings, and every meeting', () => {
    markOpened('2026-11-27-1630-point-nova');
    markOpened('2026-11-28-1000-atelier-vega');
    forgetOpened(['2026-11-27-1630-point-nova']);
    expect(stored()).not.toContain('2026-11-27-1630-point-nova');
    expect(stored()).toContain('2026-11-28-1000-atelier-vega');

    clearOpened();
    expect(opened.ids).toEqual([]);
    expect(localStorage.getItem(KEY)).toBeNull();
  });
});
