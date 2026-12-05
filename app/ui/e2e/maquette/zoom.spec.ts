// Text zoomed to 200 % (⌘+ in the app, or in a browser): a 1200 px window is 600 CSS px wide.
// The layout reflows instead of clipping (WCAG 1.4.4 and 1.4.10), against the fake backend (mock.ts).
import { expect, test, type Page } from '@playwright/test';

const nav = (page: Page) => page.getByRole('navigation', { name: 'Navigation principale' });
const main = (page: Page) => page.locator('main.content');

async function open(page: Page, route: string) {
  await page.setViewportSize({ width: 600, height: 780 });
  await page.goto(`/#${route}`);
  // Chromium puts the pointer at (0, 0) on a new page, on the left edge where hovering opens
  // the collapsed sidebar over the content: move it away.
  await page.mouse.move(400, 400);
  await expect(nav(page)).toBeHidden();
}

test('narrow window: the sidebar collapses on its own, without changing the saved choice', async ({ page }) => {
  await open(page, '/meetings');
  const show = page.getByRole('button', { name: 'Afficher la barre latérale' });
  await expect(show).toBeInViewport();
  // The button opens it over the content, and the same button in it closes it again.
  await show.click();
  await expect(nav(page)).toBeVisible();
  await expect(nav(page).getByRole('link', { name: 'Projets', exact: true })).toBeInViewport();
  await nav(page).getByRole('button', { name: 'Replier la barre latérale' }).click();
  await expect(nav(page)).toBeHidden();
  expect(await page.evaluate(() => localStorage.getItem('steno.sidebar.collapsed'))).toBeNull();
  // Wide again: the sidebar is back where the user left it.
  await page.setViewportSize({ width: 1200, height: 780 });
  await expect(nav(page)).toBeVisible();
  await expect(page.getByRole('button', { name: 'Replier la barre latérale' })).toHaveAttribute('aria-expanded', 'true');
});

test('narrow window: the meeting report is not cut off', async ({ page }) => {
  await open(page, '/meetings/daily-orion');
  const detail = page.getByRole('region', { name: 'Détail de la réunion' });
  await expect(detail.getByRole('heading', { name: 'Daily ORION' })).toBeInViewport();
  await expect(detail.getByRole('heading', { name: 'En bref' })).toBeInViewport();
  await expect(page.getByRole('region', { name: 'Liste des réunions' }).getByRole('searchbox')).toBeInViewport();
});

test('narrow window: the project page is not cut off', async ({ page }) => {
  await open(page, '/projects/1');
  const detail = page.getByRole('region', { name: 'Détail du projet' });
  await expect(detail.getByRole('heading', { name: 'ORION', exact: true })).toBeInViewport();
  await expect(detail.getByRole('link', { name: /Daily ORION/ })).toBeInViewport();
});

test('narrow window: listening can be stopped, and the requests panel can be scrolled to', async ({ page }) => {
  await open(page, '/live');
  const live = main(page);
  await live.getByRole('button', { name: 'Démarrer l’écoute' }).click();
  await expect(live.getByRole('button', { name: 'Arrêter l’écoute' })).toBeInViewport();
  await expect(live.getByRole('region', { name: 'Transcription en direct' })).toBeInViewport();
  const ask = live.getByLabel('Demander à Sténo');
  await ask.scrollIntoViewIfNeeded();
  await expect(ask).toBeInViewport();
});
