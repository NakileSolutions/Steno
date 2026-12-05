// Several meetings checked in the list and shared at once (one archive of Sténo files), then the
// archive opened, against the fake backend (mock.ts, whose archives hold JSON instead of a zip).
import { expect, test, type Download } from '@playwright/test';

async function content(download: Download): Promise<Buffer> {
  return (await download.createReadStream()).toArray().then((c) => Buffer.concat(c));
}

type MockArchive = { format: string; files: { name: string; data: string }[] };

test('partager deux réunions en une archive, puis l’ouvrir', async ({ page }) => {
  await page.goto('/#/meetings');
  const list = page.getByRole('region', { name: 'Liste des réunions' });
  await expect(list.getByRole('link', { name: /Daily ORION/ })).toBeVisible();
  await list.getByRole('checkbox', { name: 'Sélectionner « Daily ORION »', exact: true }).check();
  await list.getByRole('checkbox', { name: 'Sélectionner « 1:1 Thomas »', exact: true }).check();
  const bar = page.getByRole('toolbar', { name: 'Actions sur la sélection' });
  await expect(bar).toContainText('2 réunions sélectionnées');

  // The confidential meeting is named before anything is written.
  await bar.getByRole('button', { name: 'Partager…' }).click();
  const share = page.getByRole('dialog', { name: 'Partager 2 réunions' });
  await expect(share).toContainText('1 fichier dans l’archive');
  const left = share.getByRole('note', { name: 'Éléments laissés de côté' });
  await expect(left).toContainText('1:1 Thomas');
  await expect(left).toContainText('confidentielle');
  await share.getByRole('checkbox', { name: /Inclure les transcriptions/ }).check();
  const [download] = await Promise.all([page.waitForEvent('download'), share.getByRole('button', { name: 'Télécharger' }).click()]);
  expect(download.suggestedFilename()).toMatch(/^steno-reunions-\d{4}-\d{2}-\d{2}\.zip$/);
  await expect(share).toBeHidden();
  const archive = JSON.parse((await content(download)).toString('utf8')) as MockArchive;
  expect(archive.files.map((f) => f.name)).toEqual(['daily-orion.steno']);

  // Received from someone else: the daily, as a new meeting, and the user's own copy of it.
  const inner = JSON.parse(Buffer.from(archive.files[0].data, 'base64').toString('utf8')) as Record<string, unknown>;
  const received = { ...inner, share_id: 'share-synthetic-archive', sender: 'Inès Garnier', meeting: { ...(inner.meeting as object), title: 'Revue reçue' } };
  const sent: MockArchive = {
    ...archive,
    files: [...archive.files, { name: 'revue-recue.steno', data: Buffer.from(JSON.stringify(received), 'utf8').toString('base64') }],
  };
  const [chooser] = await Promise.all([page.waitForEvent('filechooser'), page.getByRole('button', { name: 'Ouvrir un fichier Sténo…' }).click()]);
  await chooser.setFiles({ name: 'reunions.zip', mimeType: 'application/zip', buffer: Buffer.from(JSON.stringify(sent), 'utf8') });
  const dialog = page.getByRole('dialog', { name: 'Importer une archive' });
  await expect(dialog).toContainText('2 fichiers Sténo');
  await expect(dialog).toContainText('Revue reçue');
  await expect(dialog.getByRole('list', { name: 'Fichiers de l’archive' }).getByText('déjà présente', { exact: true })).toBeVisible();
  await expect(dialog.getByRole('combobox', { name: 'Projet des réunions importées' })).toHaveValue('');
  await expect(page.getByRole('link', { name: /Revue reçue/ })).toHaveCount(0);
  await dialog.getByRole('button', { name: 'Importer', exact: true }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByText('Archive importée : 1 réunion importée, 1 déjà présente.', { exact: true })).toBeVisible();
  await expect(list.getByRole('link', { name: /Revue reçue/ })).toBeVisible();
});
