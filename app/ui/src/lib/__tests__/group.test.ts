import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { SEARCH_LIMIT, byStart, dateRange, groupByDay, groupHits, insertChrono, isOverdue, searchCapped } from '../group';
import type { MeetingSummary, SearchHit } from '../types';

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-11-26T15:00:00+01:00'));
});
afterEach(() => vi.useRealTimers());

const m = (id: string, started_at: string): MeetingSummary => ({
  id, title: id, title_source: null, started_at, ended_at: null, status: 'done', confidential: false,
  agent_provider: null, correlation: 'on_demand', call_app: null, correlated: false, open_actions: 0, segment_count: 0, snippet: null,
});

describe('groupByDay', () => {
  it('regroupe les réunions consécutives du même jour', () => {
    const g = groupByDay([
      m('a', '2026-11-26T14:00:00+01:00'),
      m('b', '2026-11-26T09:30:00+01:00'),
      m('c', '2026-11-25T11:00:00+01:00'),
      m('d', '2026-11-20T11:00:00+01:00'),
    ]);
    expect(g.map((x) => [x.day, x.items.map((i) => i.id)])).toEqual([
      ["Aujourd'hui", ['a', 'b']],
      ['Hier', ['c']],
      ['Vendredi 20 novembre', ['d']],
    ]);
  });
  it('keeps the same day of two different years under separate headings (#429)', () => {
    const g = groupByDay([m('this-year', '2026-11-20T11:00:00+01:00'), m('last-year', '2025-11-20T11:00:00+01:00')]);
    expect(g.map((x) => [x.day, x.items.map((i) => i.id)])).toEqual([
      ['Vendredi 20 novembre', ['this-year']],
      ['Jeudi 20 novembre 2025', ['last-year']],
    ]);
  });
  it('liste vide', () => {
    expect(groupByDay([])).toEqual([]);
  });
});

describe('byStart', () => {
  it('sorts by instant whatever the offset each time was written with', () => {
    // 08:00 UTC in Paris, 13:30 UTC in New York: the later one sorts first as text.
    const list = [m('new-york', '2026-11-30T08:30:00-05:00'), m('paris', '2026-11-30T09:00:00+01:00')];
    expect(list.sort(byStart).map((x) => x.id)).toEqual(['paris', 'new-york']);
  });
});

describe('groupHits', () => {
  it('regroupe par réunion dans l’ordre d’arrivée', () => {
    const h = (meeting_id: string, snippet: string): SearchHit => ({ meeting_id, title: meeting_id, started_at: '2026-11-26T10:00:00+01:00', kind: 'segment', snippet, ts: null, segment_id: null });
    const g = groupHits([h('x', '1'), h('y', '2'), h('x', '3')]);
    expect(g.map((x) => [x.id, x.hits.map((i) => i.snippet)])).toEqual([['x', ['1', '3']], ['y', ['2']]]);
  });
});

describe('dateRange', () => {
  const g = (id: string, started_at: string) => ({ id, title: id, started_at, hits: [] });
  it('spans the earliest and latest meeting whatever the relevance order', () => {
    // Relevance order, as the core returns it: a recent meeting first, an older one that only
    // matched in its summary last, another one in the middle.
    const r = dateRange([
      g('recent', '2026-11-12T10:00:00+01:00'),
      g('oldest', '2026-03-03T09:00:00+01:00'),
      g('newest', '2026-11-20T14:00:00+01:00'),
      g('middle', '2026-06-15T11:00:00+02:00'),
    ]);
    expect(r).toEqual({ from: '2026-03-03T09:00:00+01:00', to: '2026-11-20T14:00:00+01:00' });
  });
  it('compares instants, not strings, across UTC offsets', () => {
    // 23:30+00:00 is after 00:15+01:00 the next day in string order, but before it in time.
    const r = dateRange([g('a', '2026-10-25T23:30:00+00:00'), g('b', '2026-10-26T00:15:00+01:00')]);
    expect(r).toEqual({ from: '2026-10-26T00:15:00+01:00', to: '2026-10-25T23:30:00+00:00' });
  });
  it('one meeting, or none', () => {
    expect(dateRange([g('a', '2026-11-26T10:00:00+01:00')])).toEqual({ from: '2026-11-26T10:00:00+01:00', to: '2026-11-26T10:00:00+01:00' });
    expect(dateRange([])).toBeNull();
  });
});

describe('searchCapped', () => {
  const h = (kind: SearchHit['kind'], i: number): SearchHit => ({ meeting_id: `m${i % 7}`, title: null, started_at: '2026-11-26T10:00:00+01:00', kind, snippet: String(i), ts: null, segment_id: null });
  const many = (kind: SearchHit['kind'], n: number) => Array.from({ length: n }, (_, i) => h(kind, i));
  it('is set when the sentences or the summaries reached the limit', () => {
    expect(SEARCH_LIMIT).toBe(100);
    expect(searchCapped([...many('segment', SEARCH_LIMIT), ...many('report', 3)])).toBe(true);
    expect(searchCapped([...many('segment', 12), ...many('report', SEARCH_LIMIT)])).toBe(true);
  });
  it('is not set below the limit, even with more hits than the limit in all', () => {
    expect(searchCapped([...many('segment', SEARCH_LIMIT - 1), ...many('report', SEARCH_LIMIT - 1)])).toBe(false);
    expect(searchCapped([])).toBe(false);
  });
});

describe('isOverdue', () => {
  it('en retard si ouverte et échéance passée', () => {
    expect(isOverdue({ status: 'open', due: '2026-11-25' })).toBe(true);
    expect(isOverdue({ status: 'open', due: '2026-11-26' })).toBe(false);
    expect(isOverdue({ status: 'done', due: '2026-11-01' })).toBe(false);
  });
  it('une échéance libre (« vendredi ») ou absente n’est jamais en retard', () => {
    expect(isOverdue({ status: 'open', due: 'vendredi' })).toBe(false);
    expect(isOverdue({ status: 'open', due: null })).toBe(false);
  });
});

describe('insertChrono', () => {
  it('range une phrase arrivée en retard à sa place', () => {
    const l: { id: number; t0: number | null }[] = [{ id: 1, t0: 2 }, { id: 2, t0: 35 }];
    expect(insertChrono(l, { id: 3, t0: 24 })).toBe(1);
    expect(l.map((x) => x.id)).toEqual([1, 3, 2]);
    insertChrono(l, { id: 4, t0: 40 });
    insertChrono(l, { id: 5, t0: null });
    expect(l.map((x) => x.id)).toEqual([1, 3, 2, 4, 5]);
  });
});
