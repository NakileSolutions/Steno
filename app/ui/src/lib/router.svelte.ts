// Routage minimal par hash : `#/meetings/<id>?tab=report`.
import { tick } from 'svelte';

export type Route = { path: string; parts: string[]; query: Record<string, string> };

/** Analyse un hash (`#/meetings/abc?tab=report`) ; vide → `/meetings`. */
export function parseHash(hash: string): Route {
  const raw = hash.replace(/^#/, '') || '/meetings';
  // Split before decoding, then decode each part exactly once: `decodeURI` for the path,
  // `URLSearchParams` for the query. Decoding the query beforehand would turn a typed `%25`
  // back into `%` and let `URLSearchParams` decode it again (issue #425).
  const cut = raw.indexOf('?');
  let p = cut < 0 ? raw : raw.slice(0, cut);
  const q = cut < 0 ? '' : raw.slice(cut + 1);
  try {
    p = decodeURI(p);
  } catch {
    // Badly encoded path: kept as is.
  }
  const path = p.startsWith('/') ? p : '/' + p;
  const query: Record<string, string> = {};
  new URLSearchParams(q).forEach((v, k) => (query[k] = v));
  return { path, parts: path.split('/').filter(Boolean), query };
}

const parse = () => parseHash(location.hash);

export const router = $state<{ route: Route }>({ route: parse() });

/** Route en attente d'une transition : le `hashchange` qui suit ne la relance pas. */
let pending: Route | null = null;

type VTDocument = Document & { startViewTransition?: (cb: () => Promise<void> | void) => unknown };

/** Transition entre vues (View Transitions API) quand la section principale change. */
function transitionTo(next: Route): boolean {
  const doc = document as VTDocument;
  if (typeof doc.startViewTransition !== 'function') return false;
  if (next.parts[0] === router.route.parts[0]) return false;
  if (doc.visibilityState === 'hidden' || matchMedia('(prefers-reduced-motion: reduce)').matches) return false;
  try {
    pending = next;
    doc.startViewTransition(async () => {
      // Une navigation plus récente l'a emporté entre-temps : on ne revient pas en arrière.
      if (pending !== next) return;
      pending = null;
      router.route = next;
      await tick();
    });
    return true;
  } catch {
    pending = null;
    return false;
  }
}

function apply(next: Route, animate: boolean) {
  if (animate && transitionTo(next)) return;
  pending = null;
  router.route = next;
}

const same = (a: Route, b: Route) =>
  a.path === b.path && JSON.stringify(a.query) === JSON.stringify(b.query);

type NavOpts = { replace?: boolean; transition?: boolean };

/**
 * Asked before the route changes, by a screen that could lose something (unsaved Settings
 * changes): `true` lets the route change now, `false` keeps it, and a promise (the user is asked)
 * resolves to whether to go on.
 */
export type LeaveGuard = (next: Route) => boolean | Promise<boolean>;
let guard: LeaveGuard | null = null;
/** The navigation waiting for the guard's answer; a newer navigation meanwhile replaces its target. */
let asking: { hash: string; opts: NavOpts } | null = null;

/** Registers the guard asked before the route changes; the returned function removes it. */
export function setLeaveGuard(g: LeaveGuard): () => void {
  guard = g;
  return () => {
    if (guard === g) guard = null;
  };
}

/** Whether the guard holds the navigation to `hash` back (now, or until the user answers). */
function heldBack(next: Route, hash: string, opts: NavOpts): boolean {
  if (asking) {
    asking = { hash, opts };
    return true;
  }
  const answer = guard ? guard(next) : true;
  if (typeof answer === 'boolean') return !answer;
  asking = { hash, opts };
  answer.then(
    (ok) => {
      const go = asking;
      asking = null;
      if (ok && go) goTo(go.hash, go.opts);
    },
    () => (asking = null),
  );
  return true;
}

const hashOf = (r: Route) => {
  const q = new URLSearchParams(r.query).toString();
  return '#' + r.path + (q ? '?' + q : '');
};

window.addEventListener('hashchange', () => {
  const next = parse();
  const shown = pending ?? router.route;
  if (same(next, shown)) return;
  // A link or Back/Forward already changed the address: it shows the current screen again while
  // the guard decides, and going on replaces that entry instead of adding one.
  if (heldBack(next, location.hash, { replace: true, transition: true })) {
    history.replaceState(null, '', hashOf(shown));
    return;
  }
  apply(next, true);
});

function goTo(hash: string, opts: NavOpts) {
  if (opts.replace) history.replaceState(null, '', hash);
  else if (location.hash !== hash) location.hash = hash;
  apply(parse(), !!opts.transition);
}

/**
 * Navigation synchrone par défaut (le DOM peut être interrogé après `await tick()`).
 * `transition: true` anime le changement de section (la mise à jour devient alors asynchrone).
 * A screen's leave guard can hold it back until the user answers ([`setLeaveGuard`]).
 */
export function navigate(to: string, opts: NavOpts = {}): void {
  const hash = '#' + (to.startsWith('/') ? to : '/' + to);
  if (heldBack(parseHash(hash), hash, opts)) return;
  goTo(hash, opts);
}

export function href(to: string): string {
  return '#' + (to.startsWith('/') ? to : '/' + to);
}

/** Met à jour un paramètre de la route courante sans ajouter d'entrée d'historique. */
export function setQuery(patch: Record<string, string | null>): void {
  const q = { ...router.route.query };
  for (const [k, v] of Object.entries(patch)) {
    if (v === null) delete q[k];
    else q[k] = v;
  }
  const s = new URLSearchParams(q).toString();
  navigate(router.route.path + (s ? '?' + s : ''), { replace: true });
}
