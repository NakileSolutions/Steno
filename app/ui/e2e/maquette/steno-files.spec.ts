// `.steno` files against the fake backend (mock.ts, whose files hold JSON instead of a zip):
// share a meeting or a project (download), then open files with the file picker.
import { expect, test, type Download, type Page } from '@playwright/test';
import crypto from 'node:crypto';

const detail = (page: Page) => page.getByRole('region', { name: 'Détail de la réunion' });

async function content(download: Download): Promise<Buffer> {
  return (await download.createReadStream()).toArray().then((c) => Buffer.concat(c));
}

/** The fake backend's file, with `edit` applied to its JSON. */
function edited(file: Buffer, edit: (json: Record<string, unknown>) => void): Buffer {
  const json = JSON.parse(file.toString('utf8')) as Record<string, unknown>;
  edit(json);
  return Buffer.from(JSON.stringify(json), 'utf8');
}

/** « Ouvrir un fichier Sténo… » in the meeting list (shown next to the open meeting). */
async function openFile(page: Page, buffer: Buffer, name = 'reunion.steno') {
  const [chooser] = await Promise.all([page.waitForEvent('filechooser'), page.getByRole('button', { name: 'Ouvrir un fichier Sténo…' }).click()]);
  await chooser.setFiles({ name, mimeType: 'application/x-steno', buffer });
}

test.describe('fichiers .steno', () => {
  test('partager une réunion, puis ouvrir des fichiers reçus', async ({ page }) => {
    // A confidential meeting cannot be shared: the entry says why.
    await page.goto('/#/meetings/one-on-one-thomas?tab=transcript');
    await detail(page).getByRole('button', { name: /Exporter la transcription/ }).click();
    const blocked = page.getByRole('menuitem', { name: /Partager en fichier Sténo/ });
    await expect(blocked).toBeDisabled();
    await expect(blocked).toHaveAttribute('title', 'Réunion confidentielle : partage impossible.');
    await page.keyboard.press('Escape');

    // Share: the transcript goes in only when asked.
    await page.goto('/#/meetings/daily-orion');
    await detail(page).getByRole('button', { name: 'Exporter', exact: true }).click();
    await page.getByRole('menuitem', { name: /Partager en fichier Sténo/ }).click();
    const share = page.getByRole('dialog', { name: 'Partager en fichier Sténo' });
    await expect(share.getByRole('checkbox', { name: /Inclure la transcription/ })).not.toBeChecked();
    await share.getByRole('checkbox', { name: /Inclure la transcription/ }).check();
    const [download] = await Promise.all([page.waitForEvent('download'), share.getByRole('button', { name: 'Télécharger' }).click()]);
    expect(download.suggestedFilename()).toBe('daily-orion.steno');
    await expect(share).toBeHidden();
    const file = await content(download);
    const json = JSON.parse(file.toString('utf8')) as { transcript: boolean; sender: string; segments: unknown[] };
    expect(json.transcript).toBe(true);
    expect(json.sender).toBe('Camille');
    expect(json.segments.length).toBeGreaterThan(0);

    // The user's own meeting: opened directly, no window.
    await openFile(page, file);
    await expect(page).toHaveURL(/#\/meetings\/daily-orion$/);
    await expect(page.getByRole('dialog', { name: 'Importer une réunion' })).toBeHidden();

    // A meeting received from someone else: the window shows what the file holds, nothing is
    // imported before « Importer ».
    const received = edited(file, (j) => {
      j.share_id = 'share-synthetic-received';
      j.sender = 'Inès Garnier';
      (j.meeting as Record<string, unknown>).title = 'Revue reçue';
    });
    await openFile(page, received);
    const dialog = page.getByRole('dialog', { name: 'Importer une réunion' });
    await expect(dialog).toContainText('Revue reçue');
    await expect(dialog).toContainText('Envoyée par Inès Garnier');
    await expect(dialog).toContainText('Nom saisi par l’expéditeur, non vérifié.');
    await expect(dialog).toContainText('Transcription incluse');
    // Its time overlaps a meeting of the mock, so the merge is offered first: this test imports it
    // as a new meeting.
    await dialog.getByRole('radio', { name: 'Nouvelle réunion' }).check();
    await expect(dialog.getByRole('checkbox', { name: /Confidentielle/ })).not.toBeChecked();
    await expect(dialog.getByRole('combobox', { name: 'Projet de la réunion importée' })).toHaveValue('');
    await dialog.getByRole('button', { name: 'Annuler' }).click();
    await expect(dialog).toBeHidden();
    await expect(page.getByRole('link', { name: /Revue reçue/ })).toHaveCount(0);

    await openFile(page, received);
    await dialog.getByRole('radio', { name: 'Nouvelle réunion' }).check();
    await dialog.getByRole('button', { name: 'Importer' }).click();
    await expect(dialog).toBeHidden();
    await expect(detail(page).getByRole('heading', { name: 'Revue reçue' })).toBeVisible();
    await expect(detail(page).getByText(/Importée de Inès Garnier le .* \(exportée le .*\)/)).toBeVisible();

    // A newer export of it: its meeting opens and offers the update, with both senders.
    const newer = edited(received, (j) => {
      j.exported_at = new Date(Date.now() + 60_000).toISOString();
      j.sender = 'Inès G.';
    });
    await openFile(page, newer);
    await expect(detail(page).getByRole('heading', { name: 'Revue reçue' })).toBeVisible();
    const banner = detail(page).getByRole('status').filter({ hasText: 'Une version plus récente' });
    await expect(banner).toContainText('reçue de Inès G.');
    await expect(banner).toContainText('Import précédent : Inès Garnier.');
    await banner.getByRole('button', { name: 'Mettre à jour' }).click();
    await expect(page.getByText('Réunion mise à jour.')).toBeVisible();
    await expect(banner).toBeHidden();
    await expect(detail(page).getByText(/Importée de Inès G\. le/)).toBeVisible();

    // Not a Sténo file: the error, and no window.
    await openFile(page, Buffer.from('not a steno file'), 'faux.steno');
    await expect(page.getByText('Ce fichier n’est pas un fichier Sténo.')).toBeVisible();
    await expect(dialog).toBeHidden();
  });

  test('fusionner une réunion reçue avec celle du même moment', async ({ page }) => {
    await page.goto('/#/meetings/daily-orion');
    await detail(page).getByRole('button', { name: 'Exporter', exact: true }).click();
    await page.getByRole('menuitem', { name: /Partager en fichier Sténo/ }).click();
    const share = page.getByRole('dialog', { name: 'Partager en fichier Sténo' });
    await share.getByRole('checkbox', { name: /Inclure la transcription/ }).check();
    const [download] = await Promise.all([page.waitForEvent('download'), share.getByRole('button', { name: 'Télécharger' }).click()]);
    const file = await content(download);

    // Someone else's recording of the same daily: one sentence and one decision the user does not have.
    const received = edited(file, (j) => {
      j.share_id = 'share-synthetic-merge';
      j.sender = 'Inès Garnier';
      (j.meeting as Record<string, unknown>).title = 'Daily vue par Inès';
      const segments = j.segments as Record<string, unknown>[];
      segments.push({ ...segments[segments.length - 1], id: 990001, text: 'Phrase entendue seulement par Inès.' });
      (j.decisions as string[]).push('Décision notée seulement par Inès');
    });
    await openFile(page, received);
    const dialog = page.getByRole('dialog', { name: 'Importer une réunion' });
    // A meeting at the same time: merging is the default.
    await expect(dialog.getByRole('radio', { name: /Fusionner avec une réunion existante/ })).toBeChecked();
    await expect(dialog).toContainText('« Daily ORION » a eu lieu en même temps');
    // The meeting at the same time, preselected.
    await expect(dialog.getByRole('radio', { name: /^Daily ORION/ })).toBeChecked();
    await expect(dialog).toContainText('Le titre, le projet et la confidentialité restent ceux de « Daily ORION ».');
    await expect(page.getByRole('link', { name: /Daily vue par Inès/ })).toHaveCount(0);
    await dialog.getByRole('button', { name: 'Fusionner' }).click();
    await expect(dialog).toBeHidden();
    await expect(page).toHaveURL(/#\/meetings\/daily-orion$/);
    await expect(page.getByText(/Réunion fusionnée : 1 phrase ajoutée \(\d+ déjà présentes\) ; 0 action, 1 décision et 0 lien ajoutés\./)).toBeVisible();
    await expect(detail(page).getByRole('heading', { name: 'Daily ORION' })).toBeVisible();
    await page.goto('/#/meetings/daily-orion?tab=transcript');
    await expect(detail(page).getByText('Phrase entendue seulement par Inès.')).toBeVisible();

    // The same file again: the merged meeting opens, no window, no new meeting.
    await page.goto('/#/meetings');
    await openFile(page, received);
    await expect(page).toHaveURL(/#\/meetings\/daily-orion$/);
    await expect(dialog).toBeHidden();
    await expect(page.getByRole('link', { name: /Daily vue par Inès/ })).toHaveCount(0);
  });

  test('partager un projet, puis importer un projet reçu', async ({ page }) => {
    // The confidential meeting joins ORION: it will be left out of the file, and named first.
    await page.goto('/#/meetings/one-on-one-thomas');
    await detail(page).getByLabel('Projet de la réunion').selectOption({ label: 'ORION' });
    await expect(detail(page).getByLabel('Projet de la réunion')).toHaveValue('1');

    await page.goto('/#/projects/1');
    const project = page.getByRole('region', { name: 'Détail du projet' });
    await project.getByRole('button', { name: 'Actions du projet' }).click();
    await page.getByRole('menuitem', { name: 'Partager le projet (fichier Sténo)…' }).click();
    const share = page.getByRole('dialog', { name: 'Partager le projet en fichier Sténo' });
    await expect(share).toContainText('1 réunion dans le fichier');
    const leftOut = share.getByRole('note', { name: 'Réunions laissées de côté' });
    await expect(leftOut).toContainText('1 réunion laissée de côté');
    await expect(leftOut).toContainText('confidentielle');
    await share.getByRole('checkbox', { name: /Inclure les transcriptions/ }).check();
    const [download] = await Promise.all([page.waitForEvent('download'), share.getByRole('button', { name: 'Télécharger' }).click()]);
    expect(download.suggestedFilename()).toBe('orion.steno');
    await expect(share).toBeHidden();
    const file = await content(download);
    const json = JSON.parse(file.toString('utf8')) as { kind: string; project: { name: string }; meetings: { meeting: { id: string }; segments: unknown[] }[] };
    expect(json.kind).toBe('project');
    expect(json.project.name).toBe('ORION');
    expect(json.meetings.map((m) => m.meeting.id)).toEqual(['daily-orion']);
    expect(json.meetings[0].segments.length).toBeGreaterThan(0);
    expect(file.toString('utf8')).not.toContain('one-on-one-thomas');

    // The user's own project: its window marks the meeting already here and adds to ORION by default.
    await page.goto('/#/meetings');
    await openFile(page, file, 'orion.steno');
    const dialog = page.getByRole('dialog', { name: 'Importer un projet' });
    await expect(dialog).toContainText('1 déjà présente');
    await expect(dialog.getByRole('radio', { name: 'Ajouter les réunions à un projet existant' })).toBeChecked();
    await expect(dialog.getByRole('combobox', { name: 'Projet où ajouter les réunions' })).toHaveValue('1');
    await dialog.getByRole('button', { name: 'Annuler' }).click();
    await expect(dialog).toBeHidden();

    // A project received from someone else: a new project by default; nothing before « Importer ».
    const received = edited(file, (j) => {
      j.share_id = 'share-synthetic-project';
      j.sender = 'Inès Garnier';
      (j.project as Record<string, unknown>).name = 'Projet reçu';
      const m = (j.meetings as Record<string, unknown>[])[0];
      m.share_id = 'share-synthetic-project-meeting';
      (m.meeting as Record<string, unknown>).title = 'Daily reçue';
    });
    await openFile(page, received, 'projet-recu.steno');
    await expect(dialog).toContainText('Projet reçu');
    await expect(dialog).toContainText('Envoyé par Inès Garnier');
    await expect(dialog).toContainText('Transcriptions incluses');
    await expect(dialog.getByRole('radio', { name: /Créer un nouveau projet/ })).toBeChecked();
    await expect(page.getByRole('link', { name: /Daily reçue/ })).toHaveCount(0);
    await dialog.getByRole('button', { name: 'Importer' }).click();
    await expect(dialog).toBeHidden();
    await expect(project.getByRole('heading', { name: 'Projet reçu', exact: true })).toBeVisible();
    await expect(project.getByRole('link', { name: /Daily reçue/ })).toBeVisible();
    await expect(page.getByText('Projet importé : 1 réunion importée.')).toBeVisible();
  });

  test('protéger un fichier par un mot de passe, puis l’ouvrir avec', async ({ page }) => {
    const password = 'synthétique-42';
    await page.goto('/#/meetings/daily-orion');
    await detail(page).getByRole('button', { name: 'Exporter', exact: true }).click();
    await page.getByRole('menuitem', { name: /Partager en fichier Sténo/ }).click();
    const share = page.getByRole('dialog', { name: 'Partager en fichier Sténo' });
    await share.getByRole('checkbox', { name: 'Protéger par un mot de passe' }).check();
    await expect(share).toContainText('Le mot de passe ne peut pas être récupéré');
    await share.getByLabel('Mot de passe', { exact: true }).fill(password);
    await share.getByLabel('Confirmer le mot de passe').fill('autre chose');
    await share.getByRole('button', { name: 'Télécharger' }).click();
    await expect(share.getByRole('alert')).toHaveText('Les mots de passe ne correspondent pas.');
    await share.getByLabel('Confirmer le mot de passe').fill(password);
    const [download] = await Promise.all([page.waitForEvent('download'), share.getByRole('button', { name: 'Télécharger' }).click()]);
    await expect(share).toBeHidden();
    const locked = await content(download);
    const outer = JSON.parse(locked.toString('utf8')) as { format: string; file: string };
    expect(outer.format).toBe('steno-mock-locked');
    expect(locked.toString('utf8')).not.toContain('Daily');

    // Opened: the password window first. Cancel: nothing opens.
    await openFile(page, locked);
    const prompt = page.getByRole('dialog', { name: 'Fichier protégé par un mot de passe' });
    await expect(prompt).toBeVisible();
    await prompt.getByRole('button', { name: 'Annuler' }).click();
    await expect(prompt).toBeHidden();

    // A meeting received from someone else, protected: a wrong password is said in the window,
    // the right one leads to the usual confirmation window.
    const received = edited(Buffer.from(outer.file, 'base64'), (j) => {
      j.share_id = 'share-synthetic-protected';
      j.sender = 'Inès Garnier';
      (j.meeting as Record<string, unknown>).title = 'Revue protégée';
    });
    const check = crypto.createHash('sha256').update(password).digest('hex');
    const protectedFile = Buffer.from(JSON.stringify({ format: 'steno-mock-locked', check, file: received.toString('base64') }), 'utf8');
    await openFile(page, protectedFile);
    await expect(prompt).toBeVisible();
    await prompt.getByLabel('Mot de passe du fichier').fill('pas le bon mot');
    await prompt.getByRole('button', { name: 'Ouvrir' }).click();
    await expect(prompt.getByRole('alert')).toHaveText('Mot de passe incorrect ou fichier endommagé.');
    await prompt.getByLabel('Mot de passe du fichier').fill(password);
    await prompt.getByRole('button', { name: 'Ouvrir' }).click();
    await expect(prompt).toBeHidden();
    const dialog = page.getByRole('dialog', { name: 'Importer une réunion' });
    await expect(dialog).toContainText('Revue protégée');
    await dialog.getByRole('radio', { name: 'Nouvelle réunion' }).check();
    await dialog.getByRole('button', { name: 'Importer' }).click();
    await expect(dialog).toBeHidden();
    await expect(detail(page).getByRole('heading', { name: 'Revue protégée' })).toBeVisible();
  });
});
