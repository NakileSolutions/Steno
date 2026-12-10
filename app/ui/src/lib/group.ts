// Regroupements et prédicats purs utilisés par les listes (réunions, recherche, actions).

import { dayLabel, isoDate } from './format';
import type { Action, MeetingSummary, SearchHit } from './types';

/** Regroupe des réunions (déjà triées) par jour : « Aujourd'hui », « Hier », « Lundi 24 novembre »… */
export function groupByDay(list: MeetingSummary[]): { day: string; items: MeetingSummary[] }[] {
  const out: { day: string; items: MeetingSummary[] }[] = [];
  for (const m of list) {
    const day = dayLabel(m.started_at);
    const last = out.at(-1);
    if (last && last.day === day) last.items.push(m);
    else out.push({ day, items: [m] });
  }
  return out;
}

/**
 * Sort order of meetings by start, oldest first, comparing instants: a time keeps the offset of
 * the place and season it was written in (`09:00+01:00` is before `08:30-05:00`).
 */
export function byStart(a: Pick<MeetingSummary, 'started_at'>, b: Pick<MeetingSummary, 'started_at'>): number {
  const d = Date.parse(a.started_at) - Date.parse(b.started_at);
  return Number.isNaN(d) ? a.started_at.localeCompare(b.started_at) : d;
}

export type HitGroup = { id: string; title: string | null; started_at: string; hits: SearchHit[] };

/** Regroupe les résultats de recherche par réunion, dans l'ordre d'arrivée. */
export function groupHits(hits: SearchHit[]): HitGroup[] {
  const map = new Map<string, HitGroup>();
  for (const h of hits) {
    let g = map.get(h.meeting_id);
    if (!g) map.set(h.meeting_id, (g = { id: h.meeting_id, title: h.title, started_at: h.started_at, hits: [] }));
    g.hits.push(h);
  }
  return [...map.values()];
}

/**
 * Earliest and latest meeting among search results (`null`: none). The groups come in relevance
 * order, not by date, so neither the first nor the last one is an end of the range. Compares
 * instants: two meetings can carry different UTC offsets (daylight saving time).
 */
export function dateRange(groups: Pick<HitGroup, 'started_at'>[]): { from: string; to: string } | null {
  if (!groups.length) return null;
  const at = (iso: string) => {
    const t = Date.parse(iso);
    return Number.isNaN(t) ? 0 : t;
  };
  let from = groups[0].started_at;
  let to = from;
  for (const g of groups) {
    if (at(g.started_at) < at(from)) from = g.started_at;
    if (at(g.started_at) > at(to)) to = g.started_at;
  }
  return { from, to };
}

/** Most hits the core returns for each kind (sentences, notes, summaries) of a search (`search`, docs/contracts.md). */
export const SEARCH_LIMIT = 100;

/** A kind of hit reached [SEARCH_LIMIT]: the less relevant ones were left out. */
export function searchCapped(hits: Pick<SearchHit, 'kind'>[], limit = SEARCH_LIMIT): boolean {
  const counts = new Map<SearchHit['kind'], number>();
  for (const h of hits) counts.set(h.kind, (counts.get(h.kind) ?? 0) + 1);
  return [...counts.values()].some((n) => n >= limit);
}

/** Action ouverte dont l'échéance (date ISO) est passée. Une échéance libre (« vendredi ») n'est jamais en retard. */
export function isOverdue(a: Pick<Action, 'status' | 'due'>, today: Date = new Date()): boolean {
  return a.status === 'open' && !!a.due && /^\d{4}-\d{2}-\d{2}/.test(a.due) && a.due.slice(0, 10) < isoDate(today);
}

/**
 * Insère une phrase à sa place chronologique (début `t0`) : les deux canaux arrivent avec un
 * décalage, une longue phrase du micro après les réponses courtes de l'appel. Renvoie l'indice.
 */
export function insertChrono<T extends { t0: number | null }>(list: T[], item: T): number {
  if (item.t0 == null) {
    list.push(item);
    return list.length - 1;
  }
  let i = list.length;
  while (i > 0) {
    const prev = list[i - 1].t0;
    if (prev == null || prev <= item.t0) break;
    i--;
  }
  list.splice(i, 0, item);
  return i;
}

/** Replaces the item of `list` with the same id as `item`, or appends it; true when appended. */
export function upsertById<T extends { id: number }>(list: T[], item: T): boolean {
  const i = list.findIndex((x) => x.id === item.id);
  if (i < 0) list.push(item);
  else list[i] = item;
  return i < 0;
}
