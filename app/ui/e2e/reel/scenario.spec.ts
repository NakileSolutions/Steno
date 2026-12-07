// Scénario complet contre le cœur réel : `steno serve` sur une base neuve, faux CLI `claude`,
// simulateur audio qui rejoue fixtures/daily-45min.jsonl (×40) une fois l'écoute démarrée.
import { expect, test } from '@playwright/test';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { go, main, nav, openMeeting, passOnboarding } from './helpers';

test.describe.configure({ mode: 'serial' });

// Repository folder given to the core by the first test, removed even when that test fails.
let repoDir: string | undefined;
test.afterAll(() => {
  if (repoDir) fs.rmSync(repoDir, { recursive: true, force: true });
});

test('réunion complète : écoute manuelle, demandes, compte rendu, corrélation, recherche, export', async ({ page }) => {
  await passOnboarding(page);

  // L'appel Teams est signalé, mais rien ne démarre seul.
  const st = await (await page.request.post('/api/invoke/live_state', { data: {} })).json();
  expect(st.call).toEqual({ active: true, app: 'teams', app_name: 'Microsoft Teams', title: 'Daily ORION' });
  await nav(page).getByRole('link', { name: 'En direct', exact: true }).click();
  const live = main(page);
  await expect(live.getByText('Appel Teams détecté : Daily ORION')).toBeVisible();
  await expect(nav(page).getByText('Appel Teams détecté')).toBeVisible();
  await page.waitForTimeout(2000);
  await expect(live.getByRole('region', { name: 'Transcription en direct' })).toHaveCount(0);

  await live.getByRole('button', { name: 'Démarrer l’écoute' }).click();
  await expect(live.getByRole('heading', { name: 'Daily ORION' })).toBeVisible();
  await expect(live.getByText(/Pour arrêter : bouton, ⌃⌥S, ou dites « Sténo, arrête l’écoute »/)).toBeVisible();

  // La transcription défile.
  const tx = live.getByRole('region', { name: 'Transcription en direct' });
  await expect(tx.getByText('Bonjour à tous, on commence la daily ?')).toBeAttached({ timeout: 20_000 });
  await expect(tx.getByText('le verrou de créneau côté ms-booking').first()).toBeAttached({ timeout: 20_000 });

  // Demande vocale : « Sténo, cherche les erreurs Datadog sur ms-booking… ».
  const feed = live.getByRole('complementary', { name: 'Demandes à Sténo' });
  const voice = feed.locator('article.req', { hasText: 'les erreurs Datadog sur ms-booking' });
  await expect(voice).toBeVisible({ timeout: 30_000 });
  await expect(voice.getByText('Terminée', { exact: true })).toBeVisible({ timeout: 60_000 });
  await expect(voice).toContainText('src/SlotLock.kt:42');

  // Demande tapée.
  const ask = live.getByLabel('Demander à Sténo');
  await ask.fill('Où est géré le verrou de créneau ?');
  await live.getByRole('button', { name: 'Envoyer' }).click();
  const typed = feed.locator('article.req', { hasText: 'Où est géré le verrou de créneau ?' });
  await expect(typed.getByText('Terminée', { exact: true })).toBeVisible({ timeout: 60_000 });
  await expect(typed).toContainText(/SlotLock|verrou/);

  // Demande d'écriture : refusée.
  await ask.fill('Poste ça sur Slack');
  await live.getByRole('button', { name: 'Envoyer' }).click();
  const slack = feed.locator('article.req', { hasText: 'Poste ça sur Slack' });
  await expect(slack.getByText('Refusée', { exact: true })).toBeVisible({ timeout: 60_000 });

  // On laisse passer la décision, l'action de Marie et la note vocale, puis on arrête.
  await expect(tx.getByText('Je relancerai le support Brindille cet après-midi.').first()).toBeAttached({ timeout: 90_000 });
  // Contexte, document (texte extrait par le cœur) et format pendant la réunion, puis arrêt en un clic.
  await live.getByRole('button', { name: 'Contexte' }).click();
  const dlg = page.getByRole('dialog', { name: 'Contexte du compte rendu' });
  await dlg.getByLabel('Contexte').fill('Daily ORION : suivre le verrou de créneau.');
  await dlg.locator('input[type=file]').setInputFiles({ name: 'notes-creneaux.csv', mimeType: 'text/csv', buffer: Buffer.from('sujet;état\nverrou de créneau;en cours\n') });
  await expect(dlg.getByText('notes-creneaux.csv')).toBeVisible();
  await expect(dlg.getByText('CSV', { exact: true })).toBeVisible();
  await dlg.getByLabel('Format du compte rendu').selectOption('daily');
  await dlg.getByRole('button', { name: 'Terminé' }).click();
  await live.getByRole('button', { name: 'Arrêter l’écoute' }).click();

  // The meeting ends at once; the window then offers to write the summary (nothing automatic).
  const ended = page.getByRole('dialog', { name: 'Réunion terminée' });
  await expect(ended.getByLabel('Contexte')).toHaveValue('Daily ORION : suivre le verrou de créneau.', { timeout: 30_000 });
  await ended.getByRole('button', { name: 'Rédiger maintenant' }).click();
  await expect(ended).toBeHidden();
  const detail = page.getByRole('region', { name: 'Détail de la réunion' });
  await openMeeting(page, /Daily ORION/);
  await expect(detail.getByTitle('Appel Teams')).toBeVisible();
  const report = detail.locator('article.report');
  await expect(report).toContainText('verrou de créneau', { timeout: 90_000 });
  await expect(report).toContainText('Marie');
  await expect(detail.locator('details.ctxbox summary')).toContainText('contexte · 1 document · format choisi');
  const actions = detail.locator('ul.actions');
  await expect(actions.locator('li', { hasText: 'APP-1234' })).toContainText('Marie');

  // Corrélation → version 2.
  await detail.getByRole('button', { name: 'Corréler' }).click();
  await expect(detail.getByRole('heading', { name: 'Liens avec le code et les outils' }).first()).toBeVisible({ timeout: 90_000 });
  await expect(detail.getByLabel('Version du compte rendu')).toContainText('Version 2 · corrélée');
  await expect(detail.getByText('Corrélée').first()).toBeVisible();

  // Actions du projet vérifiées par l'agent (lecture seule) : une proposition par action, que
  // l'on confirme ou écarte ; aucune action n'est fermée sans nous.
  const invoke = async (cmd: string, data: Record<string, unknown> = {}) => {
    const r = await page.request.post(`/api/invoke/${cmd}`, { data });
    expect(r.ok(), `${cmd} : ${await r.text()}`).toBe(true);
    return r.json();
  };
  repoDir = fs.mkdtempSync(path.join(os.tmpdir(), 'steno-e2e-repo-'));
  const repo = await invoke('add_repo', { path: repoDir });
  const project = await invoke('create_project', { name: 'ORION' });
  const meetingId = (await invoke('list_meetings', {})).find((m: { title: string | null }) => m.title === 'Daily ORION').id;
  await invoke('set_meeting_project', { meetingId, projectId: project.id });
  await go(page, `/projects/${project.id}?tab=actions`);
  const pd = page.getByRole('region', { name: 'Détail du projet' });
  await pd.getByRole('button', { name: 'Vérifier avec l’agent' }).click();
  const checks = pd.getByRole('group', { name: 'Vérification de l’agent' });
  await expect(checks).toHaveCount(2, { timeout: 60_000 });
  const looksDone = checks.filter({ hasText: 'Semble faite' });
  await expect(looksDone).toContainText('src/export.rs:12');
  await expect(pd.getByLabel(/^Fait : .*APP-1234/)).not.toBeChecked();
  await looksDone.getByRole('button', { name: /Écarter la vérification/ }).click();
  await expect(checks).toHaveCount(1);
  await expect(checks).toContainText('Rien trouvé');
  // État du projet : rédigé à la demande ; la proposition de contexte attend notre accord.
  await pd.getByRole('tab', { name: 'État' }).click();
  await pd.getByRole('button', { name: 'Rédiger l’état du projet' }).click();
  await expect(pd.getByRole('article', { name: 'État du projet' })).toContainText('verrou de créneau', { timeout: 60_000 });
  const proposal = pd.getByRole('region', { name: 'Mise à jour du contexte de base proposée' });
  await expect(proposal).toContainText('Mise en production prévue mardi.');
  expect((await invoke('get_project', { id: project.id })).context).toBe('');
  await proposal.getByRole('button', { name: 'Remplacer le contexte' }).click();
  await expect(proposal).toHaveCount(0);
  expect((await invoke('get_project', { id: project.id })).context).toContain('Mise en production prévue mardi.');
  await invoke('delete_project', { id: project.id });
  await invoke('remove_repo', { id: repo.id });
  await openMeeting(page, /Daily ORION/);

  // Transcription et demandes de la réunion.
  await detail.getByRole('tab', { name: /Demandes/ }).click();
  await expect(detail.locator('article.req', { hasText: 'Poste ça sur Slack' }).getByText('Refusée', { exact: true })).toBeVisible();

  // Export markdown.
  await detail.getByRole('tab', { name: /Compte rendu/ }).click();
  await detail.getByRole('button', { name: 'Exporter' }).click();
  const [download] = await Promise.all([
    page.waitForEvent('download'),
    detail.getByRole('menuitem', { name: /Enregistrer en Markdown/ }).click(),
  ]);
  expect(download.suggestedFilename()).toMatch(/daily-orion\.md$/);
  const md = fs.readFileSync((await download.path())!, 'utf8');
  expect(md).toContain('verrou de créneau');
  await expect(page.getByText(/Enregistré : .*daily-orion\.md/)).toBeVisible();
  // Transcription en sous-titres.
  await detail.getByRole('tab', { name: /Transcription/ }).click();
  await detail.getByRole('button', { name: /Exporter la transcription/ }).click();
  const [srt] = await Promise.all([page.waitForEvent('download'), detail.getByRole('menuitem', { name: /SRT/ }).click()]);
  expect(srt.suggestedFilename()).toMatch(/transcription\.srt$/);
  expect(fs.readFileSync((await srt.path())!, 'utf8')).toMatch(/^1\n\d{2}:\d{2}:\d{2},\d{3} --> /);

  // Recherche plein texte.
  await nav(page).getByRole('link', { name: 'Recherche', exact: true }).click();
  await page.getByLabel('Rechercher dans toutes les réunions').fill('Brindille');
  await expect(main(page).getByRole('link', { name: /Daily ORION/ }).first()).toBeVisible();
  await expect(main(page).locator('mark', { hasText: 'Brindille' }).first()).toBeVisible();

  // Décisions & actions : cocher une action.
  await nav(page).getByRole('link', { name: 'Décisions & actions', exact: true }).click();
  const box = page.getByLabel(/^Fait : .*APP-1234/);
  await expect(box).not.toBeChecked();
  await box.check();
  await expect(box).toBeChecked();
  await page.getByLabel('Statut').selectOption('done');
  await expect(page.getByLabel(/^Fait : .*APP-1234/)).toBeChecked();
  await page.getByRole('tab', { name: 'Décisions' }).click();
  await expect(page.getByText(/verrou de créneau/).first()).toBeVisible();

  // L'état persiste côté serveur (rechargement complet).
  await page.reload();
  await page.getByLabel('Statut').selectOption('done');
  await expect(page.getByLabel(/^Fait : .*APP-1234/)).toBeChecked();
});

test('réglages : apps de visio enregistrées par le cœur', async ({ page }) => {
  await go(page, '/settings?section=audio');
  const apps = page.getByRole('group', { name: 'Apps de visio' });
  // Le cœur tourne sur la même machine que le test : FaceTime n'existe que sur macOS.
  const mac = process.platform === 'darwin';
  for (const name of ['Microsoft Teams', 'Slack', 'Zoom', 'Webex', 'Discord', ...(mac ? ['FaceTime'] : []), 'Navigateur (Google Meet…)']) {
    await expect(apps.getByText(name, { exact: true })).toBeVisible();
  }
  if (!mac) await expect(apps.getByText('FaceTime', { exact: true })).toHaveCount(0);
  await expect(page.getByLabel('Surveiller Navigateur (Google Meet…)')).not.toBeChecked();
  await expect(apps.getByText(/capte tout le son du navigateur/)).toBeVisible();
  await page.getByLabel('Surveiller Zoom').uncheck();
  await expect(page.getByText('Modifications non enregistrées')).toBeVisible();
  await apps.getByRole('button', { name: 'Ajouter une app' }).click();
  const form = apps.getByRole('form', { name: 'Ajouter une app' });
  await form.getByLabel('Nom').fill('Google Chat');
  await form.getByLabel('Identifiant de bundle').fill('com.google.chat');
  await expect(form.getByText('google-chat', { exact: true })).toBeVisible();
  await form.getByRole('button', { name: 'Ajouter', exact: true }).click();
  // Save only once the new app is in the list: a CI run once saved without it.
  await expect(form).toHaveCount(0);
  await expect(page.getByLabel('Surveiller Google Chat')).toBeChecked();
  await page.getByRole('button', { name: 'Enregistrer' }).click();
  await expect(page.getByText('Réglages enregistrés.')).toBeVisible();

  await page.reload();
  await expect(page.getByLabel('Surveiller Zoom')).not.toBeChecked();
  await expect(page.getByLabel('Surveiller Google Chat')).toBeChecked();
  const s = await (await page.request.post('/api/invoke/get_settings', { data: {} })).json();
  expect(s.audio.auto_detect_calls).toBe(true);
  expect(s.audio.call_apps.find((a: { id: string }) => a.id === 'google-chat')).toMatchObject({ name: 'Google Chat', bundles: ['com.google.chat'], enabled: true, browser: false });

  // Remise en l'état.
  await page.getByLabel('Surveiller Zoom').check();
  await apps.getByRole('button', { name: 'Supprimer Google Chat' }).click();
  await page.getByRole('button', { name: 'Enregistrer' }).click();
  await expect(page.getByText('Réglages enregistrés.')).toBeVisible();
});
