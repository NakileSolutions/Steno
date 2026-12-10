// Extracts of a meeting (issue #947), by keyboard only, against the fake backend (mock.ts):
// choose a passage of the transcript (never an aside), save it with a title, rename it, find it
// with Search, delete it.
import { expect, test } from '@playwright/test';

test('save, rename, find and delete an extract, by keyboard only', async ({ page }) => {
  await page.goto('/#/meetings/daily-orion?tab=transcript');
  const main = page.locator('main');
  // Asides shown, to check that they cannot be chosen.
  await main.getByRole('switch', { name: 'Afficher les phrases privées' }).focus();
  await page.keyboard.press('Space');
  await expect(main.locator('li.seg.private')).not.toHaveCount(0);
  const choose = main.getByRole('button', { name: 'Choisir un passage' });
  await choose.focus();
  await page.keyboard.press('Enter');
  await expect(choose).toHaveAttribute('aria-pressed', 'true');

  // An aside has no checkbox: it can never be in an extract.
  await expect(main.locator('li.seg.private').getByRole('checkbox')).toHaveCount(0);
  await expect(main.locator('li.seg.private .nopick').first()).toBeVisible();
  const pick = (text: string) => main.locator('li.seg', { hasText: text }).getByRole('checkbox');
  // The focus went to the first sentence's checkbox.
  await expect(main.locator('ol.segs').getByRole('checkbox').first()).toBeFocused();
  await pick('Sur APP-1251, je propose').focus();
  await page.keyboard.press('Space');
  // Shift+Space ticks every sentence since the last one ticked.
  await pick('Donc décision : pagination par 500').focus();
  await page.keyboard.press('Shift+Space');
  const bar = main.getByRole('group', { name: 'Nouvel extrait' });
  await expect(bar).toContainText('3 phrases choisies');

  await bar.getByRole('textbox', { name: 'Titre ou commentaire de l’extrait (facultatif)' }).focus();
  await page.keyboard.type('Pagination du batch');
  await page.keyboard.press('Enter');
  await expect(page.getByText('Extrait enregistré : Pagination du batch', { exact: true })).toBeVisible();
  await expect(bar).toBeHidden();
  await expect(choose).toBeFocused();
  const list = main.getByRole('list', { name: 'Extraits' });
  const item = list.locator('li.extract');
  await expect(item).toHaveCount(1);
  await expect(item).toContainText('Pagination du batch');
  await expect(item).toContainText('3 phrases');
  await expect(item).toContainText('Sur APP-1251, je propose');

  // Rename from its menu (WAI-ARIA menu button: End goes to « Supprimer… », ArrowUp to « Renommer… »).
  await item.getByRole('button', { name: 'Actions sur l’extrait « Pagination du batch »' }).focus();
  await page.keyboard.press('Enter');
  await page.keyboard.press('End');
  await page.keyboard.press('ArrowUp');
  await expect(page.getByRole('menuitem', { name: 'Renommer…' })).toBeFocused();
  await page.keyboard.press('Enter');
  const rename = page.getByRole('dialog', { name: 'Renommer l’extrait' });
  await expect(rename).toBeVisible();
  await page.keyboard.press('ControlOrMeta+A');
  await page.keyboard.type('Décision pagination 500');
  await page.keyboard.press('Enter');
  await expect(item).toContainText('Décision pagination 500');

  // Search finds it by its title, and opens the transcript at its first sentence.
  await page.goto('/#/search');
  await page.getByRole('searchbox', { name: 'Rechercher dans toutes les réunions' }).fill('décision pagination');
  await page.keyboard.press('Enter');
  const hit = page.locator('a.hit', { hasText: 'Décision pagination 500' });
  await expect(hit).toBeVisible();
  await expect(hit.locator('.kind')).toHaveText('Extrait');
  await hit.focus();
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/tab=transcript&segment=/);

  // Delete it: the transcript keeps its sentences.
  const item2 = page.locator('main').getByRole('list', { name: 'Extraits' }).locator('li.extract');
  await item2.getByRole('button', { name: 'Actions sur l’extrait « Décision pagination 500 »' }).focus();
  await page.keyboard.press('Enter');
  await page.keyboard.press('End');
  await expect(page.getByRole('menuitem', { name: 'Supprimer…' })).toBeFocused();
  await page.keyboard.press('Enter');
  const confirm = page.getByRole('dialog', { name: 'Supprimer l’extrait ?' });
  await confirm.getByRole('button', { name: 'Supprimer', exact: true }).focus();
  await page.keyboard.press('Enter');
  await expect(page.getByText('Extrait supprimé.', { exact: true })).toBeVisible();
  await expect(page.locator('main').getByRole('list', { name: 'Extraits' })).toHaveCount(0);
  await expect(page.locator('main').locator('li.seg', { hasText: 'Sur APP-1251, je propose' })).toBeVisible();
});
