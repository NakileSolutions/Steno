import { afterAll, describe, expect, it, vi } from 'vitest';
import { calendarDate, shortDate } from '../format';

// `vitest.config.ts` pins Europe/Paris, east of UTC, where a date-only due date parsed at UTC
// midnight still lands on the right day. Run this file west of UTC (#428). The formatters are
// created lazily and cached per module, so switching before the first call is enough.
const pinned = process.env.TZ;
process.env.TZ = 'America/New_York';
// Dates of another year show it (#429): pin the clock so the expectations hold every year.
vi.useFakeTimers({ toFake: ['Date'] });
vi.setSystemTime(new Date('2026-12-05T12:00:00Z'));
afterAll(() => {
  vi.useRealTimers();
  process.env.TZ = pinned;
});

describe('due dates west of UTC', () => {
  it('runs in a zone with a negative UTC offset', () => {
    expect(new Date('2026-12-05T12:00:00Z').getTimezoneOffset()).toBeGreaterThan(0);
  });

  it('shows a date-only due date on its own day', () => {
    expect(shortDate('2026-12-05')).toBe('5 déc.');
    expect(shortDate('2027-01-01')).toBe('1 janv. 2027');
  });

  it('builds a date-only value at local midnight', () => {
    const d = calendarDate('2026-12-05');
    expect([d.getFullYear(), d.getMonth(), d.getDate(), d.getHours()]).toEqual([2026, 11, 5, 0]);
  });

  it('keeps instants with a time as instants', () => {
    expect(shortDate('2026-12-05T02:00:00Z')).toBe('4 déc.');
  });
});
