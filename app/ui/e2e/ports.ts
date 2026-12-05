// Ports of the test servers (see playwright.config.ts).
//
// Free ports are picked once per run (issue #437), so that two checkouts can run the end-to-end
// tests at the same time and a server left running elsewhere (`npm run preview`, another
// worktree) is never tested instead of this checkout's build. The main Playwright process picks
// them when it loads the config and passes them to its workers through `STENO_E2E_PORTS`, as it
// does for the API token. Set `STENO_E2E_PORTS` yourself (JSON, same keys) to choose them.
import { execFileSync } from 'node:child_process';

const KEYS = ['maquette', 'reel', 'voix', 'captures', 'slack'] as const;
export type ServerKey = (typeof KEYS)[number];
const VAR = 'STENO_E2E_PORTS';

/**
 * `n` distinct ports that are free now: all listened on at once (port 0: the system chooses),
 * then released. Done in a child process because the config is loaded synchronously.
 */
export function freePorts(n: number): number[] {
  const script = `
    const net = require('node:net');
    const servers = [];
    for (let i = 0; i < ${n}; i++) {
      const s = net.createServer();
      servers.push(new Promise((ok, ko) => { s.on('error', ko); s.listen(0, '127.0.0.1', () => ok(s)); }));
    }
    Promise.all(servers).then((all) => {
      process.stdout.write(all.map((s) => s.address().port).join(','));
      for (const s of all) s.close();
    });`;
  const out = execFileSync(process.execPath, ['-e', script], { encoding: 'utf8' });
  const ports = out.split(',').map(Number);
  if (ports.length !== n || ports.some((p) => !Number.isInteger(p) || p <= 0)) throw new Error(`no free ports: "${out}"`);
  return ports;
}

/** The ports in `STENO_E2E_PORTS`, or `undefined` if it is missing or does not name them all. */
export function parsePorts(raw: string | undefined): Record<ServerKey, number> | undefined {
  if (!raw) return undefined;
  try {
    const v = JSON.parse(raw) as Record<string, unknown>;
    if (KEYS.every((k) => Number.isInteger(v[k]) && (v[k] as number) > 0)) return Object.fromEntries(KEYS.map((k) => [k, v[k]])) as Record<ServerKey, number>;
  } catch {
    // Picked again below.
  }
  return undefined;
}

function ports(): Record<ServerKey, number> {
  const set = parsePorts(process.env[VAR]);
  if (set) return set;
  const picked = freePorts(KEYS.length);
  const out = Object.fromEntries(KEYS.map((k, i) => [k, picked[i]])) as Record<ServerKey, number>;
  process.env[VAR] = JSON.stringify(out);
  return out;
}

export const PORTS: Readonly<Record<ServerKey, number>> = ports();
