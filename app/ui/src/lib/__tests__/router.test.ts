import { beforeEach, describe, expect, it } from 'vitest';
import { href, navigate, parseHash, router, setQuery } from '../router.svelte';

// Issue #425: the query used to be decoded twice (decodeURI, then URLSearchParams).
const tricky = ['a%20b', 'x%41y', '100%de', '50%25 budget', '50%', '100%', 'C++', 'a+b', 'a&b', '&', 'été', '#tag', 'q=1', 'why?', ' lead space'];

describe('parseHash', () => {
  it('va sur les réunions par défaut', () => {
    expect(parseHash('')).toEqual({ path: '/meetings', parts: ['meetings'], query: {} });
    expect(parseHash('#')).toEqual({ path: '/meetings', parts: ['meetings'], query: {} });
  });

  it('découpe chemin et paramètres', () => {
    expect(parseHash('#/meetings/daily-orion?tab=requests&request=req-1')).toEqual({
      path: '/meetings/daily-orion',
      parts: ['meetings', 'daily-orion'],
      query: { tab: 'requests', request: 'req-1' },
    });
  });

  it('ajoute la barre initiale et décode', () => {
    expect(parseHash('#search?q=ms%20booking').query.q).toBe('ms booking');
    expect(parseHash('#settings').path).toBe('/settings');
    expect(parseHash('#/meetings/r%C3%A9union').parts[1]).toBe('réunion');
  });

  it('tolère un hash mal encodé', () => {
    expect(parseHash('#/search?q=100%').path).toBe('/search');
  });

  it('decodes a query written by URLSearchParams exactly once', () => {
    for (const v of tricky) {
      expect(parseHash('#/search?' + new URLSearchParams({ q: v })).query.q, v).toBe(v);
    }
  });

  it('decodes a query written with encodeURIComponent exactly once', () => {
    for (const v of tricky) {
      expect(parseHash('#/search?q=' + encodeURIComponent(v)).query.q, v).toBe(v);
    }
  });

  it('decodes the path exactly once and keeps a literal ? inside a query value', () => {
    expect(parseHash('#/meetings/50%2525').parts[1]).toBe('50%25');
    expect(parseHash('#/meetings/r%C3%A9union?tab=report').parts).toEqual(['meetings', 'réunion']);
    expect(parseHash('#/search?q=why?not').query.q).toBe('why?not');
  });

  it('keeps a malformed path as is and still reads its query', () => {
    expect(parseHash('#/meetings/100%?tab=report')).toEqual({
      path: '/meetings/100%',
      parts: ['meetings', '100%'],
      query: { tab: 'report' },
    });
  });
});

describe('navigation', () => {
  beforeEach(() => navigate('/meetings', { replace: true }));

  it('href préfixe par #/', () => {
    expect(href('/live')).toBe('#/live');
    expect(href('live')).toBe('#/live');
  });

  it('navigate met à jour le hash et la route', () => {
    navigate('/meetings/abc?tab=transcript');
    expect(location.hash).toBe('#/meetings/abc?tab=transcript');
    expect(router.route.parts).toEqual(['meetings', 'abc']);
    expect(router.route.query.tab).toBe('transcript');
  });

  it('navigate avec replace n’ajoute pas d’entrée d’historique', () => {
    const before = history.length;
    navigate('/search', { replace: true });
    expect(history.length).toBe(before);
    expect(router.route.path).toBe('/search');
  });

  it('setQuery ajoute, modifie et retire des paramètres', () => {
    navigate('/meetings/abc?tab=report');
    setQuery({ tab: 'requests', request: 'r1' });
    expect(router.route.query).toEqual({ tab: 'requests', request: 'r1' });
    setQuery({ request: null });
    expect(router.route.query).toEqual({ tab: 'requests' });
    expect(location.hash).toBe('#/meetings/abc?tab=requests');
    setQuery({ tab: null });
    expect(location.hash).toBe('#/meetings/abc');
  });

  it('setQuery round-trips tricky queries through the address', () => {
    for (const v of tricky) {
      navigate('/search', { replace: true });
      setQuery({ q: v, project: 'p-1' });
      expect(router.route.query, v).toEqual({ q: v, project: 'p-1' });
      expect(parseHash(location.hash).query, v).toEqual({ q: v, project: 'p-1' });
    }
  });

  it('a hand-built palette link keeps the query as typed', () => {
    for (const v of tricky) {
      navigate(`/search?q=${encodeURIComponent(v)}`);
      expect(router.route.query.q, v).toBe(v);
      expect(parseHash(location.hash).query.q, v).toBe(v);
    }
  });

  it('suit les changements de hash faits ailleurs', async () => {
    location.hash = '#/actions';
    await new Promise((r) => setTimeout(r, 0));
    expect(router.route.path).toBe('/actions');
  });
});
