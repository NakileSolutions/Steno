// @vitest-environment node
import { readFileSync } from 'node:fs';
import net from 'node:net';
import { afterEach, describe, expect, it } from 'vitest';
import { PORTS, freePorts, parsePorts } from '../../../e2e/ports';

// End-to-end test servers (issue #437): free ports picked once per run and shared with the
// workers, never a fixed port where another checkout's server (or `npm run preview`) may answer.

const servers: net.Server[] = [];
afterEach(async () => {
  await Promise.all(servers.splice(0).map((s) => new Promise((ok) => s.close(ok))));
});

function listen(port = 0): Promise<net.Server> {
  return new Promise((ok, ko) => {
    const s = net.createServer();
    s.on('error', ko);
    s.listen(port, '127.0.0.1', () => {
      servers.push(s);
      ok(s);
    });
  });
}
const portOf = (s: net.Server) => (s.address() as net.AddressInfo).port;

describe('end-to-end server ports', () => {
  it('picks distinct ports that can be listened on', async () => {
    const ports = freePorts(5);
    expect(new Set(ports).size).toBe(5);
    for (const p of ports) expect(portOf(await listen(p))).toBe(p);
  });

  it('never picks a port another server already listens on', async () => {
    const taken = portOf(await listen());
    for (let i = 0; i < 5; i++) expect(freePorts(5)).not.toContain(taken);
  });

  it('gives each server its own port, and passes them on to the workers', () => {
    const values = Object.values(PORTS);
    expect(Object.keys(PORTS).sort()).toEqual(['captures', 'maquette', 'reel', 'slack', 'voix']);
    expect(new Set(values).size).toBe(values.length);
    expect(parsePorts(process.env.STENO_E2E_PORTS)).toEqual(PORTS);
  });

  it('reads ports chosen in STENO_E2E_PORTS, and ignores an incomplete value', () => {
    const chosen = { maquette: 5101, reel: 5102, voix: 5103, captures: 5104, slack: 5105 };
    expect(parsePorts(JSON.stringify(chosen))).toEqual(chosen);
    expect(parsePorts(JSON.stringify({ maquette: 5101 }))).toBeUndefined();
    expect(parsePorts('not json')).toBeUndefined();
    expect(parsePorts(undefined)).toBeUndefined();
  });

  it('never reuses a server already running on the mock UI port', () => {
    const config = readFileSync(new URL('../../../playwright.config.ts', import.meta.url), 'utf8');
    expect(config).not.toMatch(/reuseExistingServer:\s*(true|!)/);
    // Vite refuses a second preview of the same checkout (a forgotten `npm run preview`).
    expect(config).toMatch(/vite preview [^`]*--bypass-lock/);
  });
});
