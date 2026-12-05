import { existsSync, readFileSync } from 'node:fs';
import { dirname, join, normalize, relative } from 'node:path';
import { describe, expect, it } from 'vitest';

// The menu bar panel and the island may only call the commands listed for them in
// `app/src-tauri/src/window_commands.rs` (#410). Each list must be exactly what the window's page
// can call: a command it uses but is not listed is refused in the app; one listed but unused is
// reachable from that page for nothing.

const SRC = join(__dirname, '../..');
const RUST = readFileSync(join(SRC, '../../src-tauri/src/window_commands.rs'), 'utf8');

/** The string list of `pub(crate) const NAME: &[&str] = &[…];`. */
function rustList(name: string): string[] {
  const m = RUST.match(new RegExp(`const ${name}: &\\[&str\\] = &\\[([^\\]]*)\\]`));
  if (!m) throw new Error(`${name} not found in window_commands.rs`);
  return [...m[1].matchAll(/"(\w+)"/g)].map((x) => x[1]);
}

function resolveImport(from: string, spec: string): string | null {
  if (!spec.startsWith('.')) return null;
  const base = normalize(join(dirname(from), spec));
  return [base, `${base}.ts`, `${base}.svelte`, join(base, 'index.ts')].find((f) => existsSync(f) && !f.endsWith('/')) ?? null;
}

/** Files reachable through relative imports from `starts`, without those in `skip`. */
function reachable(starts: string[], skip: string[]): string[] {
  const seen = new Set<string>();
  const todo = starts.map((f) => join(SRC, f));
  const skipped = new Set(skip.map((f) => join(SRC, f)));
  while (todo.length) {
    const f = todo.pop()!;
    if (seen.has(f) || skipped.has(f)) continue;
    seen.add(f);
    for (const m of readFileSync(f, 'utf8').matchAll(/(?:import|from)\s*\(?\s*['"]([^'"]+)['"]/g)) {
      const r = resolveImport(f, m[1]);
      if (r) todo.push(r);
    }
  }
  return [...seen];
}

/** Method of `api` (lib/api.ts) → command it calls. */
function apiCommands(): Map<string, string> {
  const src = readFileSync(join(SRC, 'lib/api.ts'), 'utf8');
  const body = src.slice(src.indexOf('export const api = {'));
  const keys = [...body.matchAll(/^ {2}(?:async )?(\w+)\s*[:(]/gm)];
  const out = new Map<string, string>();
  keys.forEach((k, i) => {
    const chunk = body.slice(k.index, keys[i + 1]?.index ?? body.length);
    const c = chunk.match(/(?:call|invoke)\w*(?:<[^()]*?>)?\(\s*'(\w+)'/s);
    if (c) out.set(k[1], c[1]);
  });
  return out;
}

/** Commands the page of a window can call: `api.…` methods, direct `invoke('…')` calls, and
 * `open_main` (`openMain`, called by the Tauri backend). */
function commandsOf(page: string): string[] {
  const others = ['routes/Shell.svelte', 'routes/Onboarding.svelte', 'routes/Tray.svelte', 'routes/Island.svelte'].filter((f) => f !== page);
  const files = reachable(['main.ts', 'App.svelte', page], [...others, 'lib/mock.ts', 'lib/mock-data.ts']);
  const methods = apiCommands();
  const out = new Set<string>();
  for (const f of files) {
    const src = readFileSync(f, 'utf8');
    if (relative(SRC, f) !== 'lib/api.ts') {
      for (const m of src.matchAll(/\bapi\s*\.(\w+)/g)) if (methods.has(m[1])) out.add(methods.get(m[1])!);
      if (/\bopenMain\(/.test(src)) out.add('open_main');
    }
    for (const m of src.matchAll(/\binvoke\(\s*'(\w+)'/g)) out.add(m[1]);
  }
  return [...out].sort();
}

describe('commands each window may call (window_commands.rs)', () => {
  it('the scan finds the API methods', () => {
    expect(apiCommands().get('stopMeeting')).toBe('stop_meeting');
    expect(apiCommands().get('getTranscript')).toBe('get_transcript');
  });

  it('the menu bar panel gets exactly what Tray.svelte can call', () => {
    expect(rustList('TRAY')).toEqual(commandsOf('routes/Tray.svelte'));
  });

  it('the island gets exactly what Island.svelte can call', () => {
    expect(rustList('ISLAND')).toEqual(commandsOf('routes/Island.svelte'));
  });
});
