// Several meetings checked in the list and deleted at once, against the fake backend (mock.ts).
import { expect, test } from '@playwright/test';

test('sélectionner deux réunions et les supprimer', async ({ page }) => {
  await page.goto('/#/meetings');
  const list = page.getByRole('region', { name: 'Liste des réunions' });
  await expect(list.getByRole('link', { name: /Daily ORION/ })).toBeVisible();
  await list.getByRole('checkbox', { name: 'Sélectionner « Huddle #equipe-flotte »', exact: true }).check();
  await list.getByRole('checkbox', { name: 'Sélectionner « Point incident ms-pricing »', exact: true }).check();
  const bar = page.getByRole('toolbar', { name: 'Actions sur la sélection' });
  await expect(bar).toContainText('2 réunions sélectionnées');

  // Cancel first: nothing is deleted, the selection stays.
  await bar.getByRole('button', { name: 'Supprimer…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Supprimer 2 réunions ?' });
  await expect(dialog).toContainText('Leurs transcriptions, comptes rendus, demandes et notes seront supprimés définitivement.');
  await dialog.getByRole('button', { name: 'Annuler' }).click();
  await expect(dialog).toBeHidden();
  await expect(list.getByRole('link', { name: /Huddle #equipe-flotte/ })).toBeVisible();
  await expect(bar).toContainText('2 réunions sélectionnées');

  await bar.getByRole('button', { name: 'Supprimer…' }).click();
  await dialog.getByRole('button', { name: 'Supprimer 2 réunions', exact: true }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByText('2 réunions supprimées.', { exact: true })).toBeVisible();
  await expect(list.getByRole('link', { name: /Huddle #equipe-flotte/ })).toHaveCount(0);
  await expect(list.getByRole('link', { name: /Point incident ms-pricing/ })).toHaveCount(0);
  await expect(bar).toBeHidden();
  await expect(list.getByRole('link', { name: /Daily ORION/ })).toBeVisible();
});
