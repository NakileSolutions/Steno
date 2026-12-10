// An audio or video recording imported as a meeting, against the fake backend (mock.ts): outside
// the app the window asks for the file's path, then its title, date, project and confidentiality.
import { expect, test } from '@playwright/test';

test('importer un enregistrement comme réunion', async ({ page }) => {
  await page.goto('/#/meetings');
  await page.getByRole('button', { name: 'Importer un enregistrement…', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Importer un enregistrement' });
  await dialog.getByRole('textbox', { name: 'Chemin du fichier audio ou vidéo' }).fill('/home/demo/notes.txt');
  await dialog.getByRole('button', { name: 'Continuer', exact: true }).click();
  await expect(page.getByText('Format de fichier non pris en charge.', { exact: true })).toBeVisible();

  await dialog.getByRole('textbox', { name: 'Chemin du fichier audio ou vidéo' }).fill('/home/demo/Atelier_Hublot.m4a');
  await dialog.getByRole('button', { name: 'Continuer', exact: true }).click();
  const title = dialog.getByRole('textbox', { name: 'Titre de la réunion importée' });
  await expect(title).toHaveValue('Atelier Hublot');
  await title.fill('Atelier Hublot lot deux');
  await dialog.getByRole('checkbox', { name: /Confidentielle/ }).check();
  await dialog.getByRole('textbox', { name: 'Contexte de la réunion importée' }).fill('Recette du banc de test.');
  await dialog.getByRole('button', { name: 'Importer', exact: true }).click();
  await expect(dialog.getByRole('status')).toBeVisible();

  await expect(page).toHaveURL(/#\/meetings\/.*-rec-/, { timeout: 10_000 });
  await expect(dialog).toBeHidden();
  await expect(page.getByText('Enregistrement importé.', { exact: true })).toBeVisible();
  await expect(page.getByRole('heading', { name: 'Atelier Hublot lot deux' }).first()).toBeVisible();
  await page.getByRole('tab', { name: 'Transcription', exact: true }).click();
  await expect(page.getByText('On commence par le planning du lot deux.', { exact: true })).toBeVisible();
});

test('annuler un import en cours ne crée aucune réunion', async ({ page }) => {
  await page.goto('/#/meetings');
  await page.getByRole('button', { name: 'Importer un enregistrement…', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Importer un enregistrement' });
  await dialog.getByRole('textbox', { name: 'Chemin du fichier audio ou vidéo' }).fill('/home/demo/Point_annule.wav');
  await dialog.getByRole('button', { name: 'Continuer', exact: true }).click();
  await dialog.getByRole('button', { name: 'Importer', exact: true }).click();
  await dialog.getByRole('button', { name: 'Annuler l’import', exact: true }).click();
  await expect(page.getByText('Import annulé : aucune réunion créée.', { exact: true })).toBeVisible();
  await expect(page.getByRole('region', { name: 'Liste des réunions' }).getByRole('link', { name: /Point annule/ })).toHaveCount(0);
});

test('démarrer l’écoute annule l’import en cours et le dit', async ({ page }) => {
  await page.goto('/#/meetings');
  await page.getByRole('button', { name: 'Importer un enregistrement…', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Importer un enregistrement' });
  await dialog.getByRole('textbox', { name: 'Chemin du fichier audio ou vidéo' }).fill('/home/demo/Revue_Hublot.wav');
  await dialog.getByRole('button', { name: 'Continuer', exact: true }).click();
  await dialog.getByRole('button', { name: 'Importer', exact: true }).click();
  await expect(dialog.getByRole('button', { name: 'Annuler l’import', exact: true })).toBeVisible();
  // Listening started from the desktop shortcut while the window is open.
  const started = await page.evaluate(() => (window as unknown as { __stenoMock: { startListening(): boolean } }).__stenoMock.startListening());
  expect(started).toBe(true);
  await expect(dialog.getByText('L’import a été annulé car l’écoute d’une réunion a démarré', { exact: false })).toBeVisible();
  await expect(dialog.getByText('Aucune réunion n’a été créée. Relancez l’import une fois l’écoute arrêtée.', { exact: true })).toBeVisible();
  await expect(dialog.getByRole('button', { name: 'Annuler l’import', exact: true })).toHaveCount(0);
  await dialog.getByRole('button', { name: 'Fermer', exact: true }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByRole('region', { name: 'Liste des réunions' }).getByRole('link', { name: /Revue Hublot/ })).toHaveCount(0);
});
