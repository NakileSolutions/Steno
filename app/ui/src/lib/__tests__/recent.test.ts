import { describe, expect, it, vi } from 'vitest';
import { api } from '../api';
import { initRecent, recent } from '../meetings.svelte';

// The fake backend's sample meetings are placed at fixed times of the current day (the daily at
// 09:30), so before 09:30 they would lie in the future and sort above a meeting started now. The
// clock is set to midday before the fake backend builds them (only `Date` is faked: its replies
// still come after a real short delay).
vi.hoisted(() => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(new Date(2026, 5, 15, 12, 0, 0));
});

// The sidebar's "Récentes" list, against the fake backend (`mock.ts`, which answers after a short delay).
describe('initRecent', () => {
  it('lists the meetings held and the live one, never the planned ones, however many are planned', async () => {
    const day = 86_400_000;
    // More planned meetings than the list holds, all later than every meeting held.
    for (let i = 1; i <= 8; i++) await api.planMeeting(`Plan Nova ${i}`, new Date(Date.now() + i * day).toISOString());
    const held = (await api.listMeetings({ limit: 200 })).filter((m) => m.status !== 'planned');
    expect(held.length).toBeGreaterThan(0);

    initRecent();
    await vi.waitFor(() => expect(recent.list.length).toBeGreaterThan(0));
    expect(recent.list.some((m) => m.status === 'planned')).toBe(false);
    expect(recent.list.map((m) => m.id)).toEqual(held.slice(0, 6).map((m) => m.id));

    // A meeting started now is live: it comes first after the refresh, and no planned one shows up.
    const live = await api.startMeeting('Comité Orion');
    await vi.waitFor(() => expect(recent.list[0]?.id).toBe(live.id));
    expect(recent.list[0]?.status).toBe('live');
    expect(recent.list.some((m) => m.status === 'planned')).toBe(false);
  });
});
