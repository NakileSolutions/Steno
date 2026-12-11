// Tests de bout en bout.
//  - « maquette » : `vite preview` + faux backend en mémoire (mock.ts) ;
//  - « reel »     : `steno serve` (cœur réel, base neuve, faux CLI `claude`, simulateur audio) ;
//  - « captures » : comme « reel », produit les captures de docs/screenshots (hors `npm test`).
import { chromium, defineConfig, devices } from '@playwright/test';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { PORTS } from './e2e/ports';

const UI = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(UI, '../..');
const STENO = path.join(ROOT, 'target/debug/steno');
const FAKE_BIN = path.join(ROOT, 'fixtures/fake-bin');


// Projets demandés sur la ligne de commande (tous si aucun) : on ne lance que les serveurs utiles.
function selectedProjects(): Set<string> {
  const out = new Set<string>();
  const argv = process.argv;
  argv.forEach((a, i) => {
    if (a.startsWith('--project=')) out.add(a.slice('--project='.length));
    else if (a === '--project' && argv[i + 1]) out.add(argv[i + 1]);
  });
  return out.size ? out : new Set(['maquette', 'reel']);
}
const wanted = selectedProjects();

// Dossier STENO_HOME neuf par serveur, créé une seule fois (les workers héritent de l'environnement).
function freshHome(key: string): string {
  const v = `STENO_E2E_HOME_${key.toUpperCase()}`;
  if (!process.env[v]) {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), `steno-e2e-${key}-`));
    process.env[v] = dir;
    removeOnExit(dir);
  }
  return process.env[v]!;
}

// Removes a folder this process created once the run is over. Not a `globalTeardown`: Playwright
// runs it before stopping the web servers, while `steno serve` may still be writing to its home.
// Process exit comes after they are stopped, and also covers a failed start, Ctrl-C and `--list`.
// Only the folder made by `mkdtempSync` above is removed, never one passed in the environment.
function removeOnExit(dir: string) {
  process.once('exit', () => fs.rmSync(dir, { recursive: true, force: true }));
}

// API token of the `steno serve` instances (`X-Steno-Token`), drawn once: the workers inherit
// it from the environment. Playwright adds it to every request of the page, the event stream
// and `page.request` included.
process.env.STENO_E2E_TOKEN ??= crypto.randomBytes(24).toString('hex');
const TOKEN = process.env.STENO_E2E_TOKEN;
const withToken = { extraHTTPHeaders: { 'X-Steno-Token': TOKEN } };

function stenoServer(key: keyof typeof PORTS, fixture: string, speed: number) {
  const env: Record<string, string> = {
    ...(process.env as Record<string, string>),
    STENO_HOME: freshHome(key),
    // Same language as the browser (`locale: 'fr-FR'`), whatever the computer's.
    LANGUAGE: 'fr',
    PATH: `${FAKE_BIN}${path.delimiter}${process.env.PATH ?? ''}`,
    STENO_SIDECAR: `${STENO} replay ${fixture} --speed ${speed}`,
    STENO_SERVE_TOKEN: TOKEN,
  };
  return {
    command: `"${STENO}" serve --port ${PORTS[key]} --ui "${path.join(UI, 'dist')}"`,
    url: `http://127.0.0.1:${PORTS[key]}/`,
    env,
    reuseExistingServer: false,
    timeout: 60_000,
    stdout: 'ignore' as const,
    stderr: 'pipe' as const,
  };
}

const servers = [];
if (wanted.has('maquette')) {
  servers.push({
    // `--bypass-lock`: Vite refuses a second preview of the same checkout, and a forgotten
    // `npm run preview` must not stop the tests (they use their own port).
    command: `npx vite preview --port ${PORTS.maquette} --strictPort --host 127.0.0.1 --bypass-lock`,
    url: `http://127.0.0.1:${PORTS.maquette}/`,
    // Always this checkout's build: a server already on the port is never reused (#437).
    reuseExistingServer: false,
    timeout: 60_000,
  });
}
if (wanted.has('reel')) {
  servers.push(stenoServer('reel', path.join(ROOT, 'fixtures/daily-45min.jsonl'), 40));
  servers.push(stenoServer('voix', path.join(UI, 'e2e/fixtures/arret-voix.jsonl'), 10));
  servers.push(stenoServer('slack', path.join(UI, 'e2e/fixtures/appel-slack.jsonl'), 10));
}
if (wanted.has('captures')) {
  servers.push(stenoServer('captures', path.join(ROOT, 'fixtures/daily-45min.jsonl'), 40));
}

// Chromium préinstallé (environnement d'intégration) si celui de Playwright est absent ;
// sur un poste de dev : `npx playwright install chromium`.
let executablePath: string | undefined;
try {
  if (!fs.existsSync(chromium.executablePath())) throw new Error('absent');
} catch {
  const pre = process.env.PW_CHROMIUM_PATH ?? '/opt/pw-browsers/chromium';
  if (fs.existsSync(pre)) executablePath = pre;
}

const desktop = {
  ...devices['Desktop Chrome'],
  // 'Desktop Chrome' reports Windows: the interface would show its Windows texts. The tests and
  // the screenshots show the Mac app; `?platform=linux` or `?platform=windows` tests the others.
  userAgent: devices['Desktop Chrome'].userAgent.replace(/\(Windows NT [^)]*\)/, '(Macintosh; Intel Mac OS X 10_15_7)'),
  viewport: { width: 1440, height: 900 },
  locale: 'fr-FR',
  timezoneId: 'Europe/Paris',
  launchOptions: { args: ['--lang=fr-FR'], ...(executablePath ? { executablePath } : {}) },
};

export default defineConfig({
  testDir: './e2e',
  outputDir: './test-results',
  fullyParallel: false,
  forbidOnly: !!process.env.CI,
  retries: 0,
  workers: 1,
  reporter: process.env.CI ? 'line' : [['list']],
  expect: { timeout: 10_000 },
  use: { trace: 'off', screenshot: 'only-on-failure', actionTimeout: 10_000 },
  projects: [
    {
      name: 'maquette',
      testDir: './e2e/maquette',
      use: { ...desktop, baseURL: `http://127.0.0.1:${PORTS.maquette}` },
    },
    {
      name: 'reel',
      testDir: './e2e/reel',
      timeout: 240_000,
      use: { ...desktop, ...withToken, baseURL: `http://127.0.0.1:${PORTS.reel}` },
    },
    {
      name: 'captures',
      testDir: './e2e/captures',
      timeout: 360_000,
      use: { ...desktop, ...withToken, deviceScaleFactor: 2, baseURL: `http://127.0.0.1:${PORTS.captures}` },
    },
  ],
  webServer: servers,
});
