// Parcours de l'interface contre le faux backend (vite preview, mock.ts).
import { expect, test, type Page } from '@playwright/test';

const nav = (page: Page) => page.getByRole('navigation', { name: 'Navigation principale' });
const main = (page: Page) => page.locator('main.content');

/** The window shown once listening has stopped. */
const stopWindow = (page: Page) => page.getByRole('dialog', { name: 'Réunion terminée' });

async function open(page: Page, route = '/meetings') {
  await page.goto(`/#${route}`);
  await expect(nav(page).getByRole('link', { name: 'Réunions', exact: true })).toBeVisible();
}

test.describe('navigation', () => {
  test('barre latérale', async ({ page }) => {
    await open(page);
    const sections: [string, RegExp, string][] = [
      ['En direct', /#\/live$/, 'Appel Teams détecté :'],
      ['Recherche', /#\/search/, 'Recherche'],
      ['Décisions & actions', /#\/actions$/, 'Décisions & actions'],
      ['Réglages', /#\/settings$/, 'Agent IA'],
      ['Réunions', /#\/meetings$/, 'Réunions'],
    ];
    for (const [label, url, heading] of sections) {
      await nav(page).getByRole('link', { name: label, exact: true }).click();
      await expect(page).toHaveURL(url);
      await expect(main(page).getByText(heading).first()).toBeVisible();
      await expect(nav(page).getByRole('link', { name: label, exact: true })).toHaveAttribute('aria-current', 'page');
    }
  });

  test('raccourcis ⌘1 à ⌘6', async ({ page }) => {
    await open(page);
    await page.locator('body').click({ position: { x: 900, y: 450 } });
    const expected = ['/meetings', '/projects', '/live', '/search', '/actions', '/settings'];
    for (const [i, path] of [1, 2, 3, 4, 5, 6].map((n, i) => [n, expected[i]] as const)) {
      await page.locator('body').press(`ControlOrMeta+${i}`);
      await expect(page).toHaveURL(new RegExp(`#${path}`));
      // La recherche donne le focus à son champ : on le quitte pour que le raccourci suivant s'applique.
      await page.keyboard.press('Escape');
    }
    await page.keyboard.press('ControlOrMeta+,');
    await expect(page).toHaveURL(/#\/settings/);
  });

  test('a change of screen titles the window and focuses the new heading', async ({ page }) => {
    await open(page);
    await expect(page).toHaveTitle('Réunions — Sténo');
    await page.locator('body').press('ControlOrMeta+2');
    await expect(page).toHaveTitle('Projets — Sténo');
    await expect(main(page).getByRole('heading', { level: 1, name: 'Projets', exact: true })).toBeFocused();

    // From the sidebar too, with the settings page named after the page shown.
    await nav(page).getByRole('link', { name: 'Réglages', exact: true }).click();
    await expect(page).toHaveTitle('Agent IA — Sténo');
    await expect(main(page).getByRole('heading', { level: 1, name: 'Agent IA', exact: true })).toBeFocused();

    // Search keeps the focus in its field.
    await page.locator('body').press('ControlOrMeta+4');
    await expect(page).toHaveTitle('Recherche — Sténo');
    await expect(main(page).locator('[data-search]')).toBeFocused();
  });
});

test.describe('barre latérale façon Arc', () => {
  const width = async (page: Page) => (await main(page).boundingBox())!.width;

  test('réduire (⌘\\ et bouton), aperçu au survol, état mémorisé', async ({ page }) => {
    await open(page);
    await page.mouse.move(800, 450);
    const w0 = await width(page);
    await expect(page.getByRole('button', { name: 'Replier la barre latérale' })).toHaveAttribute('aria-expanded', 'true');

    // ⌘\ : la barre disparaît complètement (pas de bande d'icônes), le contenu prend toute la largeur.
    await page.locator('body').press('ControlOrMeta+Backslash');
    await expect(nav(page)).toBeHidden();
    await expect.poll(() => width(page)).toBeGreaterThan(w0 + 200);
    const show = page.getByRole('button', { name: 'Afficher la barre latérale' });
    await expect(show).toHaveAttribute('aria-expanded', 'false');

    // Bouton flottant : redéploie ; bouton de la barre : réduit.
    await show.click();
    await expect(nav(page)).toBeVisible();
    await expect.poll(() => width(page)).toBeLessThan(w0 + 1);
    await page.getByRole('button', { name: 'Replier la barre latérale' }).click();
    await expect(nav(page)).toBeHidden();
    const wide = await width(page);

    // Survol du bord gauche : la barre glisse par-dessus le contenu, sans le rétrécir.
    await page.mouse.move(400, 450);
    await page.mouse.move(3, 450);
    await expect(nav(page)).toBeVisible();
    await expect(page.getByRole('button', { name: 'Épingler la barre latérale' })).toBeVisible();
    expect(await width(page)).toBe(wide);
    // Elle se rétracte quand la souris s'en va…
    await page.mouse.move(900, 450);
    await expect(nav(page)).toBeHidden();

    // …et cliquer un élément de l'aperçu navigue puis le referme.
    await page.mouse.move(3, 450);
    await expect(nav(page)).toBeVisible();
    await nav(page).getByRole('link', { name: 'Recherche', exact: true }).click();
    await expect(page).toHaveURL(/#\/search/);
    await expect(nav(page)).toBeHidden();

    // Mémorisé au rechargement.
    await page.reload();
    await expect(page.getByRole('button', { name: 'Afficher la barre latérale' })).toBeVisible();
    await expect(nav(page)).toBeHidden();

    // Épingler depuis l'aperçu : la barre redevient déployée durablement.
    await page.mouse.move(400, 450);
    await page.mouse.move(3, 450);
    await page.getByRole('button', { name: 'Épingler la barre latérale' }).click();
    await page.mouse.move(900, 450);
    await expect(page.getByRole('button', { name: 'Replier la barre latérale' })).toHaveAttribute('aria-expanded', 'true');
    await page.waitForTimeout(400);
    await expect(nav(page)).toBeVisible();
    await page.reload();
    await expect(nav(page)).toBeVisible();
  });

  test('au clavier : le bouton flottant reste atteignable', async ({ page }) => {
    await open(page);
    await page.getByRole('button', { name: 'Replier la barre latérale' }).focus();
    await page.keyboard.press('Enter');
    const show = page.getByRole('button', { name: 'Afficher la barre latérale' });
    await expect(show).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(page.getByRole('button', { name: 'Replier la barre latérale' })).toBeFocused();
    await expect(nav(page)).toBeVisible();
  });
});

test.describe('palette de commandes', () => {
  test('⌘K : chercher une réunion, l’ouvrir, Échap ferme', async ({ page }) => {
    await open(page);
    await page.locator('body').press('ControlOrMeta+k');
    const dlg = page.getByRole('dialog', { name: 'Palette de commandes' });
    await expect(dlg).toBeVisible();
    const box = dlg.getByRole('combobox', { name: 'Rechercher une réunion ou une commande' });
    await expect(box).toBeFocused();
    await expect(dlg.getByRole('group', { name: 'Actions' }).getByRole('option', { name: /Démarrer l’écoute/ })).toBeVisible();

    await box.fill('Brindille');
    const opt = dlg.getByRole('option', { name: /Revue d'architecture — export Brindille/ });
    await expect(opt).toBeVisible();
    await expect(opt).toHaveAttribute('aria-selected', 'true');
    // Screen readers hear the count once typing paused (WCAG 4.1.3).
    await expect(dlg.getByRole('status')).toHaveText(/^\d+ résultats?$/);
    await box.press('Enter');
    await expect(dlg).toBeHidden();
    await expect(page).toHaveURL(/#\/meetings\/revue-archi-brindille/);
    const detail = page.getByRole('region', { name: 'Détail de la réunion' });
    await expect(detail.getByRole('heading', { name: "Revue d'architecture — export Brindille" })).toBeVisible();

    // Récemment ouvert ; ↑↓ déplacent la sélection ; Échap ferme.
    // La page de la réunion peut encore être en transition : on rouvre la palette jusqu'à ce
    // qu'elle s'affiche (instable sinon sous Linux, en CI).
    await expect(async () => {
      if (!(await dlg.isVisible())) await page.locator('body').press('ControlOrMeta+k');
      await expect(dlg).toBeVisible({ timeout: 1000 });
    }).toPass({ timeout: 10_000 });
    await expect(dlg.getByRole('group', { name: 'Récemment ouvert' }).getByRole('option', { name: /Revue d'architecture/ })).toHaveAttribute('aria-selected', 'true');
    await box.press('ArrowDown');
    await expect(dlg.getByRole('option', { name: /Démarrer l’écoute/ })).toHaveAttribute('aria-selected', 'true');
    await box.press('ArrowUp');
    await box.press('ArrowUp');
    await expect(dlg.getByRole('option').last()).toHaveAttribute('aria-selected', 'true');
    await box.press('Escape');
    await expect(dlg).toBeHidden();

    // Depuis la barre latérale : aller à une section des réglages.
    await nav(page).getByRole('button', { name: /Rechercher…/ }).click();
    await expect(dlg).toBeVisible();
    await box.fill('voix');
    await expect(dlg.getByRole('option', { name: /Réglages › Voix/ })).toHaveAttribute('aria-selected', 'true');
    // Enter can land while the meeting page is still in its view transition and be lost
    // (seen on Linux in CI): press it again while the palette is still open.
    await expect(async () => {
      if (await dlg.isVisible()) await box.press('Enter');
      await expect(page).toHaveURL(/#\/settings\?section=voice/, { timeout: 1000 });
    }).toPass({ timeout: 10_000 });
    await expect(page.locator('#wake')).toBeVisible();
  });
});

test.describe('réunions', () => {
  test('liste, détail et onglets', async ({ page }) => {
    await open(page);
    const list = page.getByRole('region', { name: 'Liste des réunions' });
    await expect(list.getByRole('heading', { name: "Aujourd'hui" })).toBeVisible();
    await list.getByRole('link', { name: /Daily ORION/ }).click();
    await expect(page).toHaveURL(/#\/meetings\/daily-orion/);
    const detail = page.getByRole('region', { name: 'Détail de la réunion' });
    await expect(detail.getByRole('heading', { name: 'Daily ORION' })).toBeVisible();

    const tabs = detail.getByRole('tablist', { name: 'Sections de la réunion' });
    await expect(tabs.getByRole('tab', { name: /Compte rendu/ })).toHaveAttribute('aria-selected', 'true');
    await expect(detail.getByText('Liens avec le code et les outils').first()).toBeVisible();
    // Compte rendu : « En bref » mis en avant, décisions et actions en cartes (cases à cocher).
    await expect(detail.getByRole('region', { name: 'En bref' })).toContainText('APP-1251 bloqué');
    await expect(detail.getByRole('region', { name: /Décisions/ })).toContainText('pagination par 500');
    const acts = detail.getByRole('region', { name: /Actions/ });
    const box = acts.getByRole('checkbox', { name: 'Ajouter la reprise sur erreur dans ms-booking' });
    await expect(box).not.toBeChecked();
    await box.check();
    await expect(box).toBeChecked();
    await box.uncheck();
    await expect(box).not.toBeChecked();

    await tabs.getByRole('tab', { name: /Transcription/ }).click();
    await expect(page).toHaveURL(/tab=transcript/);
    await expect(detail.getByText('Sténo, cherche les erreurs Datadog sur ms-booking depuis hier soir.')).toBeVisible();
    // L'aparté est masqué par défaut.
    await expect(detail.getByText('Il faut que je pense à relancer Thomas')).toHaveCount(0);
    await detail.getByLabel(/Afficher les phrases privées/).check();
    await expect(detail.getByText('Il faut que je pense à relancer Thomas pour mon entretien annuel.')).toBeVisible();

    await tabs.getByRole('tab', { name: /Demandes/ }).click();
    await expect(detail.getByText('37 timeouts').first()).toBeVisible();

    await tabs.getByRole('tab', { name: /Notes/ }).click();
    await expect(detail.getByLabel('Nouvelle note')).toBeVisible();

    // Navigation au clavier entre les onglets.
    await tabs.getByRole('tab', { name: /Notes/ }).press('ArrowLeft');
    await expect(tabs.getByRole('tab', { name: /Demandes/ })).toHaveAttribute('aria-selected', 'true');
  });

  test('kept audio: a sentence plays from its time, and the audio can be deleted', async ({ page }) => {
    await open(page);
    await page.goto('/#/meetings/daily-orion?tab=transcript');
    const detail = page.getByRole('region', { name: 'Détail de la réunion' });
    const player = detail.getByRole('group', { name: 'Audio de la réunion' });
    await expect(player).toBeVisible();
    await expect(player.getByText('Cliquez une phrase pour l’écouter.')).toBeVisible();
    // Each spoken sentence offers « Écouter à partir de … »; asides never do.
    await expect(detail.getByRole('button', { name: /^Écouter à partir de/ }).first()).toBeVisible();
    await detail.getByLabel(/Afficher les phrases privées/).check();
    const aside = detail.locator('li.seg.private').first();
    await expect(aside).toBeVisible();
    await expect(aside.getByRole('button', { name: /^Écouter à partir de/ })).toHaveCount(0);

    await player.getByRole('button', { name: 'Supprimer l’audio' }).click();
    await page.getByRole('dialog').getByRole('button', { name: 'Supprimer l’audio' }).click();
    await expect(player).toHaveCount(0);
    await expect(detail.getByRole('button', { name: /^Écouter à partir de/ })).toHaveCount(0);
  });

  test('renommer un intervenant', async ({ page }) => {
    await open(page, '/meetings/daily-orion?tab=transcript');
    const detail = page.getByRole('region', { name: 'Détail de la réunion' });
    // Sans nom donné, « Eux-2 » s'affiche « Intervenant 2 ».
    await detail.locator('.toolbar').getByRole('button', { name: 'Renommer Intervenant 2', exact: true }).click();
    const input = detail.getByLabel('Nom affiché pour Eux-2');
    await input.fill('Paul');
    await input.press('Enter');
    // Focus goes back to the renamed speaker's button, not to the top of the page.
    const renamed = detail.locator('.toolbar').getByRole('button', { name: 'Renommer Paul', exact: true });
    await expect(renamed).toBeFocused();
    await expect(renamed).toContainText('Eux-2');
    await expect(detail.locator('.seg .who').getByRole('button', { name: 'Renommer Paul', exact: true }).first()).toBeVisible();
    // Escape cancels and also gives focus back.
    await renamed.click();
    await detail.getByLabel('Nom affiché pour Eux-2').press('Escape');
    await expect(renamed).toBeFocused();
    // Conservé au rechargement du détail.
    await page.getByRole('region', { name: 'Liste des réunions' }).getByRole('link', { name: /Revue d'architecture/ }).click();
    await page.getByRole('region', { name: 'Liste des réunions' }).getByRole('link', { name: /Daily ORION/ }).click();
    await page.getByRole('tab', { name: /Transcription/ }).click();
    await expect(detail.locator('.toolbar').getByRole('button', { name: /Paul/ })).toBeVisible();
  });

  test('recherche plein texte', async ({ page }) => {
    await open(page, '/search');
    const box = page.getByLabel('Rechercher dans toutes les réunions');
    await expect(box).toBeFocused();
    await box.fill('Brindille');
    await expect(page).toHaveURL(/q=Brindille/);
    const results = main(page);
    await expect(results.getByRole('link', { name: /Revue d'architecture — export Brindille/ })).toBeVisible();
    await expect(results.locator('mark', { hasText: 'Brindille' }).first()).toBeVisible();
    // Screen readers hear the count, then "no result" (WCAG 4.1.3).
    await expect(results.locator('[role="status"]:not([data-request-status])')).toHaveText(/^\d+ résultats? dans \d+ réunions?$/);
    await box.fill('zzzintrouvable');
    // The visible message, not the screen reader one.
    await expect(results.locator('.empty').getByText('Aucun résultat pour « zzzintrouvable ».')).toBeVisible();
    await expect(results.locator('[role="status"]:not([data-request-status])')).toHaveText('Aucun résultat pour « zzzintrouvable ».');

    // La touche / ouvre la recherche depuis n'importe où.
    await nav(page).getByRole('link', { name: 'Décisions & actions' }).click();
    await expect(main(page).getByRole('heading', { name: 'Décisions & actions' })).toBeVisible();
    await page.keyboard.press('/');
    await expect(page).toHaveURL(/#\/search/);
  });

  test('a sentence found by search opens at its place in the transcript', async ({ page }) => {
    await page.setViewportSize({ width: 1280, height: 560 });
    const sentence = (p: Page) => p.locator('.seg', { hasText: 'sauf blocage' });
    // Opened from the top, the late sentence is below the fold.
    await open(page, '/meetings/daily-orion?tab=transcript');
    await expect(sentence(page)).toBeAttached();
    await expect(sentence(page)).not.toBeInViewport();

    await open(page, '/search');
    await page.getByLabel('Rechercher dans toutes les réunions').fill('sauf blocage');
    await main(page).locator('a.hit', { has: page.locator('.kind:not(.rep)') }).filter({ hasText: 'sauf blocage' }).click();
    await expect(page).toHaveURL(/tab=transcript&segment=\d+/);
    await expect(sentence(page)).toBeInViewport();
    await expect(sentence(page)).toHaveClass(/flash/);
    await expect(sentence(page)).toBeFocused();
  });

  test('cocher une action comme faite', async ({ page }) => {
    await open(page, '/actions');
    const box = page.getByLabel('Fait : Ajouter la reprise sur erreur dans ms-booking');
    await expect(box).not.toBeChecked();
    await box.check();
    await expect(box).toBeChecked();
    // Filtre « À faire » : l'action disparaît, puis apparaît dans « Faites ».
    await expect(page.getByLabel('Fait : Ajouter la reprise sur erreur dans ms-booking')).toHaveCount(0, { timeout: 5000 });
    await page.getByLabel('Statut').selectOption('done');
    await expect(page.getByLabel('Fait : Ajouter la reprise sur erreur dans ms-booking')).toBeChecked();
    await page.getByRole('tab', { name: 'Décisions' }).click();
    await expect(page.getByText('pagination par 500').first()).toBeVisible();
  });
});

test.describe('écoute', () => {
  test('ne démarre jamais seule ; démarrage manuel et arrêt à la voix', async ({ page }) => {
    await open(page, '/live');
    const live = main(page);
    // Appel Teams simulé : simple proposition.
    await expect(live.getByText('Appel Teams détecté :')).toBeVisible();
    await expect(live.getByText('Refinement ORION — sprint 48')).toBeVisible();
    await expect(nav(page).getByText('Appel Teams détecté')).toBeVisible();
    await page.waitForTimeout(3500);
    await expect(live.getByText('Appel Teams détecté :')).toBeVisible();
    await expect(live.getByRole('region', { name: 'Transcription en direct' })).toHaveCount(0);

    await live.getByRole('button', { name: 'Démarrer l’écoute' }).click();
    await expect(live.getByRole('heading', { name: 'Refinement ORION — sprint 48' })).toBeVisible();
    await expect(live.getByText('Pour arrêter : bouton, ⌃⌥S, ou dites « Sténo, arrête l’écoute »')).toBeVisible();
    await expect(nav(page).getByRole('button', { name: 'Arrêter l’écoute' })).toBeVisible();
    await expect(live.getByText('On attaque le ticket APP-1260')).toBeVisible({ timeout: 8000 });

    // « Sténo, arrête l'écoute » : la réunion se termine, puis la fenêtre propose le compte rendu.
    await page.evaluate(() => (window as unknown as { __stenoMock: { say(t: string): boolean } }).__stenoMock.say('Sténo, arrête l’écoute.'));
    await expect(stopWindow(page)).toBeVisible();
    await expect(page).toHaveURL(/#\/meetings\/./);
    await stopWindow(page).getByRole('button', { name: 'Plus tard' }).click();
    await expect(main(page).getByRole('button', { name: 'Générer le compte rendu', exact: true })).toBeVisible();
    await page.getByRole('tab', { name: /Demandes/ }).click();
    await expect(page.getByText('Arrêt de l’écoute')).toBeVisible();
    await nav(page).getByRole('link', { name: 'En direct', exact: true }).click();
    await expect(live.getByText('Appel Teams détecté :')).toBeVisible({ timeout: 8000 });
  });

  // Without the window, the Live screen stays: screen readers are told of the stop there (#288).
  test('window after a stop turned off: a voice stop is announced on the Live screen', async ({ page }) => {
    await open(page, '/settings?section=reports');
    await page.getByRole('switch', { name: /Proposer contexte, documents et format à l’arrêt/ }).uncheck();
    await page.getByRole('button', { name: 'Enregistrer' }).click();
    await expect(page.getByText('Réglages enregistrés.')).toBeVisible();
    await nav(page).getByRole('link', { name: 'En direct', exact: true }).click();
    const live = main(page);
    await live.getByRole('button', { name: 'Démarrer l’écoute' }).click();
    await expect(live.getByRole('button', { name: 'Arrêter l’écoute' })).toBeVisible();
    await page.evaluate(() => (window as unknown as { __stenoMock: { say(t: string): boolean } }).__stenoMock.say('Sténo, arrête l’écoute.'));
    await expect(live.getByRole('button', { name: 'Arrêter l’écoute' })).toHaveCount(0);
    await expect(live.locator('.sr-only[role="status"]:not([data-request-status])')).toHaveText('Écoute arrêtée.');
    await expect(page.getByRole('dialog')).toHaveCount(0);
  });

  test('arrêt par le bouton et demande tapée refusée si elle publie', async ({ page }) => {
    await open(page, '/live');
    await nav(page).getByRole('button', { name: 'Démarrer l’écoute' }).click();
    const live = main(page);
    await expect(live.getByRole('button', { name: 'Arrêter l’écoute' })).toBeVisible();
    await live.getByLabel('Demander à Sténo').fill('Poste ça sur Slack');
    await live.getByRole('button', { name: 'Envoyer' }).click();
    const card = live.locator('article.req', { hasText: 'Poste ça sur Slack' });
    await expect(card.getByText('Refusée', { exact: true })).toBeVisible();
    await expect(live.getByRole('status').and(live.locator('[data-request-status]'))).toHaveText('Demande refusée : Poste ça sur Slack');
    await live.getByRole('button', { name: 'Arrêter l’écoute' }).click();
    await expect(stopWindow(page)).toBeVisible();
    await stopWindow(page).getByRole('button', { name: 'Plus tard' }).click();
    await expect(nav(page).getByRole('button', { name: 'Démarrer l’écoute' })).toBeVisible({ timeout: 8000 });
    // Nothing is being written: the meeting is not "processing" and offers to write the summary.
    await expect(main(page).getByText(/Traitement/)).toHaveCount(0);
    await expect(main(page).getByRole('button', { name: 'Générer le compte rendu', exact: true })).toBeVisible();
  });

  // Notepad (#944): keyboard only, saved while typing, a marked moment, found on the meeting's Notes tab.
  test('notepad during the meeting, by keyboard only', async ({ page }) => {
    await open(page, '/live');
    await nav(page).getByRole('button', { name: 'Démarrer l’écoute' }).click();
    const live = main(page);
    const pad = live.getByRole('region', { name: 'Notes de la réunion' });
    await expect(pad).toBeVisible();
    const line = pad.getByRole('textbox', { name: 'Nouvelle note' });
    await line.click();
    await page.keyboard.type('# Budget');
    await page.keyboard.press('Enter');
    await page.keyboard.type('- revoir le devis avec Malo');
    await page.keyboard.press('Enter');
    await page.keyboard.press('ControlOrMeta+Shift+M');
    await expect(pad.locator('li.mark')).toHaveCount(1);
    await expect(pad.locator('textarea[data-line]')).toHaveCount(3);
    await expect(pad.locator('li.heading textarea')).toHaveValue('# Budget');
    // The marked moment gets a label (↑/↓ between lines is covered by live-notepad.test.ts).
    await pad.locator('li.mark textarea').focus();
    await page.keyboard.type('Chiffre à vérifier');
    await expect(pad.locator('li.mark textarea')).toHaveValue('Chiffre à vérifier');
    await live.getByRole('button', { name: 'Arrêter l’écoute' }).click();
    await expect(stopWindow(page)).toBeVisible();
    await stopWindow(page).getByRole('button', { name: 'Plus tard' }).click();
    await page.getByRole('tab', { name: /Notes/ }).click();
    const notes = main(page).locator('textarea.note');
    await expect(notes).toHaveCount(3);
    // Listed in the order the core created them: a mark can overtake a line still being created.
    await expect
      .poll(() => notes.evaluateAll((els) => (els as HTMLTextAreaElement[]).map((e) => e.value).sort()))
      .toEqual(['# Budget', '- revoir le devis avec Malo', 'Chiffre à vérifier']);
    await expect(main(page).getByRole('textbox', { name: /^Moment marqué à/ })).toHaveValue('Chiffre à vérifier');
  });

  test('live feed: screen readers are told when the answer to a question arrives (#289)', async ({ page }) => {
    await open(page, '/live');
    await nav(page).getByRole('button', { name: 'Démarrer l’écoute' }).click();
    const live = main(page);
    await expect(live.getByRole('button', { name: 'Arrêter l’écoute' })).toBeVisible();
    const status = live.getByRole('status').and(live.locator('[data-request-status]'));
    await expect(status).toHaveText('');
    await live.getByLabel('Demander à Sténo').fill('Qu’a-t-on décidé pour la démo ?');
    await live.getByLabel('Demander à Sténo').press('Enter');
    await expect(live.locator('article.req', { hasText: 'Qu’a-t-on décidé pour la démo ?' })).toBeVisible();
    await expect(status).toHaveText('');
    await expect(status).toHaveText('Réponse prête pour « Qu’a-t-on décidé pour la démo ? » : Deux tickets proches, rien dans le code.', { timeout: 10_000 });
    // Polite: the focus stays where it was.
    await expect(live.getByLabel('Demander à Sténo')).toBeFocused();
    await live.getByRole('button', { name: 'Arrêter l’écoute' }).click();
  });

  test('live feed: "Afficher la réponse" keeps the focus and toggles the answer (#290)', async ({ page }) => {
    await open(page, '/live');
    await nav(page).getByRole('button', { name: 'Démarrer l’écoute' }).click();
    const live = main(page);
    await expect(live.getByRole('button', { name: 'Arrêter l’écoute' })).toBeVisible();
    await live.getByLabel('Demander à Sténo').fill('Où en est le ticket APP-1234 ?');
    await live.getByRole('button', { name: 'Envoyer' }).click();
    const card = live.locator('article.req', { hasText: 'Où en est le ticket APP-1234 ?' });
    await expect(card.getByText('Terminée', { exact: true })).toBeVisible({ timeout: 8000 });

    const toggle = card.getByRole('button', { name: /Afficher la réponse/ });
    await toggle.focus();
    await page.keyboard.press('Enter');
    const hide = card.getByRole('button', { name: /Masquer la réponse/ });
    await expect(hide).toBeFocused();
    await expect(hide).toHaveAttribute('aria-expanded', 'true');
    // The next Tab goes into the answer just opened, not back to the sidebar.
    await page.keyboard.press('Tab');
    await expect(card.getByRole('link', { name: 'APP-1251', exact: true })).toBeFocused();

    await hide.focus();
    await page.keyboard.press('Enter');
    await expect(card.getByRole('button', { name: /Afficher la réponse/ })).toBeFocused();
    await expect(card.getByRole('link', { name: 'APP-1251', exact: true })).toHaveCount(0);
    await live.getByRole('button', { name: 'Arrêter l’écoute' }).click();
  });

  test('sidebar: listening, pending requests and the live meeting have text for screen readers (#269)', async ({ page }) => {
    await open(page, '/live');
    await nav(page).getByRole('button', { name: 'Démarrer l’écoute' }).click();
    const live = main(page);
    await expect(live.getByRole('button', { name: 'Arrêter l’écoute' })).toBeVisible();
    // Visible-to-AT text inside the link, not an `aria-label` on a plain span (ignored by most screen readers).
    const liveLink = nav(page).getByRole('link', { name: /^En direct.*Écoute en cours/ });
    await expect(liveLink).toContainText('Écoute en cours');
    await expect(
      nav(page).getByRole('list', { name: 'Réunions récentes' }).getByRole('link', { name: /Réunion en cours/ }),
    ).toHaveCount(1);
    await live.getByLabel('Demander à Sténo').fill('Qu’a-t-on décidé pour la démo ?');
    await live.getByRole('button', { name: 'Envoyer' }).click();
    await expect(nav(page).getByRole('link', { name: /^En direct.*1 demande en cours/ })).toContainText('1 demande en cours');
    await live.getByRole('button', { name: 'Arrêter l’écoute' }).click();
  });

  test('réunion en présentiel, pause, micro coupé et rappel aux participants', async ({ page }) => {
    await open(page, '/live');
    const live = main(page);
    // Screen readers are told each change of the listening (#288): same region, new text.
    const announcer = live.locator('.sr-only[role="status"]:not([data-request-status])');
    await expect(announcer).toHaveText('');
    await live.getByRole('button', { name: /présentiel/ }).click();
    await expect(announcer).toHaveText('Écoute démarrée.');
    // Exact match: a substring would also match the start button just clicked
    // ("Plutôt une réunion en présentiel") and the meeting title.
    await expect(live.locator('.chip').getByText('En présentiel', { exact: true })).toBeVisible();
    await expect(live.getByRole('heading', { level: 1, name: 'Réunion en présentiel' })).toBeVisible();
    // Pas de son d'app en présentiel : un seul indicateur de niveau (le micro).
    await expect(live.locator('.meters .meter')).toHaveCount(1);
    await expect(live.getByText('Prévenez les participants que la réunion est transcrite.')).toBeVisible();
    await live.getByRole('button', { name: 'Masquer le rappel' }).click();
    await expect(live.getByText('Prévenez les participants')).toHaveCount(0);
    await live.getByRole('button', { name: 'Pause' }).click();
    await expect(live.getByText(/Écoute en pause/)).toBeVisible();
    await expect(announcer).toHaveText(/^Écoute mise en pause/);
    await live.getByRole('button', { name: 'Reprendre' }).click();
    await expect(live.getByText(/Écoute en pause/)).toHaveCount(0);
    await expect(announcer).toHaveText('Écoute reprise.');
    await live.getByRole('button', { name: 'Couper mon micro' }).click();
    await expect(live.getByRole('button', { name: 'Micro coupé' })).toBeVisible();
    await live.getByRole('button', { name: 'Arrêter l’écoute' }).click();
  });

  test('aside button: held with the mouse or a key, toggled by a plain activation (#266)', async ({ page }) => {
    await open(page, '/live');
    const live = main(page);
    await live.getByRole('button', { name: 'Démarrer l’écoute' }).click();
    const aside = live.locator('button.aside');
    await expect(aside).toHaveAttribute('aria-pressed', 'false');

    // Screen reader "press", Voice Control, Switch Control: a bare click, with no press before it.
    await aside.dispatchEvent('click');
    await expect(aside).toHaveAttribute('aria-pressed', 'true');
    // Latched: losing focus does not end it.
    await aside.focus();
    await aside.blur();
    await expect(aside).toHaveAttribute('aria-pressed', 'true');
    await aside.dispatchEvent('click');
    await expect(aside).toHaveAttribute('aria-pressed', 'false');

    // Held with the mouse: on while the button is down, off when released (the click that
    // follows does not latch it).
    await aside.hover();
    await page.mouse.down();
    await expect(aside).toHaveAttribute('aria-pressed', 'true');
    await page.mouse.up();
    await expect(aside).toHaveAttribute('aria-pressed', 'false');
    // A quick mouse click is a (very short) hold too: released before the state even comes
    // back, it must not latch.
    await aside.click();
    await page.waitForTimeout(300);
    await expect(aside).toHaveAttribute('aria-pressed', 'false');

    // Held with Space or Enter: same.
    for (const key of ['Space', 'Enter']) {
      await aside.focus();
      await page.keyboard.down(key);
      await expect(aside).toHaveAttribute('aria-pressed', 'true');
      await page.keyboard.up(key);
      await expect(aside).toHaveAttribute('aria-pressed', 'false');
    }

    // After a held key, the next bare click still toggles.
    await aside.dispatchEvent('click');
    await expect(aside).toHaveAttribute('aria-pressed', 'true');
    await aside.dispatchEvent('click');
    await expect(aside).toHaveAttribute('aria-pressed', 'false');
    await live.getByRole('button', { name: 'Arrêter l’écoute' }).click();
  });
});

test.describe('réglages', () => {
  test('voix : avertissements, variantes et verbe d’arrêt', async ({ page }) => {
    await open(page, '/settings?section=voice');
    const wake = page.locator('#wake');
    await expect(wake).toHaveValue('Sténo');
    // « Sténo » apparaît une fois dans l'historique sans être une commande.
    await expect(page.getByText(/Ce mot apparaît 1 fois/)).toBeVisible();
    await wake.fill('Bonjour');
    await expect(page.getByText('Mot très courant en français')).toBeVisible();
    await wake.fill('Scribouillard');
    await expect(page.getByText('Aucun risque repéré.')).toBeVisible();
    await wake.fill('Sténo');
    await expect(page.getByText(/Ce mot apparaît 1 fois/)).toBeVisible();

    await page.getByRole('button', { name: 'Générer les variantes' }).click();
    const rejected = page.locator('.rejected');
    await expect(rejected.getByText('creneau', { exact: true })).toBeVisible();
    await expect(rejected.getByText('scenario', { exact: true })).toBeVisible();

    const variants = page.getByRole('group', { name: 'Variantes', exact: true });
    await page.getByLabel('Variantes : ajouter').fill('inscrit');
    await page.getByLabel('Variantes : ajouter').press('Enter');
    await expect(page.getByText('« inscrit » refusée')).toBeVisible();
    await expect(variants.getByText('inscrit', { exact: true })).toHaveCount(0);
    await page.getByLabel('Variantes : ajouter').fill('scraïbe');
    await page.getByLabel('Variantes : ajouter').press('Enter');
    await expect(variants.getByText('scraïbe')).toBeVisible();

    const stop = page.getByRole('group', { name: 'Verbes : Arrêter l’écoute' });
    await expect(page.getByText('Arrêter l’écoute', { exact: true })).toBeVisible();
    await expect(stop.getByText("arrête l'écoute")).toBeVisible();
    await expect(stop.getByText('fin de la réunion')).toBeVisible();
    await page.getByLabel('Verbes : Arrêter l’écoute : ajouter').fill('stop steno');
    await page.getByLabel('Verbes : Arrêter l’écoute : ajouter').press('Enter');
    await page.getByRole('button', { name: 'Enregistrer' }).click();
    await expect(page.getByText('Réglages enregistrés.')).toBeVisible();
  });

  test('voice: changing the wake word flags the old one’s variants and removes them in one click (#480)', async ({ page }) => {
    await open(page, '/settings?section=voice');
    const variants = page.getByRole('group', { name: 'Variantes', exact: true });
    await expect(variants.getByRole('button', { name: 'Retirer stenau', exact: true })).toBeVisible();
    const remove = page.getByRole('button', { name: 'Retirer les variantes de « Sténo »' });
    await expect(remove).toHaveCount(0);

    await page.locator('#wake').fill('Ada');
    await expect(page.getByText('Ces variantes de « Sténo » déclenchent toujours les commandes : steno, stenau, stenot.')).toBeVisible();
    await remove.click();
    for (const v of ['steno', 'stenau', 'stenot']) await expect(variants.getByRole('button', { name: `Retirer ${v}`, exact: true })).toHaveCount(0);
    await expect(remove).toHaveCount(0);
  });

  test('audio : plus de démarrage ni d’arrêt automatiques', async ({ page }) => {
    await open(page, '/settings?section=audio');
    await expect(page.getByText('Proposer de démarrer l’écoute quand un appel commence')).toBeVisible();
    await expect(page.getByText(/Démarrer automatiquement|Fin de réunion après/)).toHaveCount(0);
    await expect(page.getByText('L’écoute ne démarre jamais seule ; une fois lancée, le son capté est celui de l’app de l’appel en cours.')).toBeVisible();
  });

  test('apps de visio : désactiver, ajouter, supprimer, avertissement navigateur', async ({ page }) => {
    await open(page, '/settings?section=audio');
    await expect(page.getByRole('heading', { name: 'Apps de visio' })).toBeVisible();
    const apps = page.getByRole('group', { name: 'Apps de visio' });
    for (const name of ['Microsoft Teams', 'Slack', 'Zoom', 'Webex', 'Discord', 'FaceTime', 'Navigateur (Google Meet…)']) {
      await expect(apps.getByText(name, { exact: true })).toBeVisible();
    }
    await expect(apps.getByText('com.tinyspeck.slackmacgap')).toBeVisible();
    await expect(page.getByLabel('Proposer de démarrer l’écoute quand un appel commence')).toBeChecked();
    // Le navigateur est désactivé par défaut, avec un avertissement clair.
    await expect(page.getByLabel('Surveiller Navigateur (Google Meet…)')).not.toBeChecked();
    await expect(apps.getByText(/capte tout le son du navigateur, y compris les autres onglets/)).toBeVisible();

    // Désactiver Zoom.
    await expect(page.getByLabel('Surveiller Zoom')).toBeChecked();
    await page.getByLabel('Surveiller Zoom').uncheck();
    await expect(page.getByText('Modifications non enregistrées')).toBeVisible();

    // Les apps de la liste par défaut ne se suppriment pas.
    await expect(apps.getByRole('button', { name: /^Supprimer/ })).toHaveCount(0);

    // Ajouter une app : identifiant de bundle vérifié, identifiant généré.
    await apps.getByRole('button', { name: 'Ajouter une app' }).click();
    const form = apps.getByRole('form', { name: 'Ajouter une app' });
    await form.getByLabel('Nom').fill('Google Chat');
    await form.getByLabel('Identifiant de bundle').fill('pas un bundle');
    await form.getByRole('button', { name: 'Ajouter', exact: true }).click();
    await expect(form.getByRole('alert')).toContainText('n’est pas un identifiant de bundle');
    await form.getByLabel('Identifiant de bundle').fill('com.google.chat');
    await expect(form.getByText('google-chat')).toBeVisible();
    await form.getByRole('button', { name: 'Ajouter', exact: true }).click();
    await expect(apps.getByText('Google Chat', { exact: true })).toBeVisible();
    await expect(apps.getByText('com.google.chat')).toBeVisible();
    await expect(page.getByLabel('Surveiller Google Chat')).toBeChecked();

    await page.getByRole('button', { name: 'Enregistrer' }).click();
    await expect(page.getByText('Réglages enregistrés.')).toBeVisible();

    // Relu depuis le backend : Zoom désactivé, Google Chat ajouté (et supprimable).
    await page.evaluate(() => (location.hash = '#/meetings'));
    await expect(page.getByRole('region', { name: 'Liste des réunions' })).toBeVisible();
    await page.evaluate(() => (location.hash = '#/settings?section=audio'));
    await expect(page.getByLabel('Surveiller Zoom')).not.toBeChecked();
    await expect(page.getByLabel('Surveiller Google Chat')).toBeChecked();
    // Un appel Zoom n'est plus signalé.
    const zoom = await page.evaluate(() => (window as unknown as { __stenoMock: { call(a: string, t: string): boolean } }).__stenoMock.call('zoom', 'Point'));
    expect(zoom).toBe(false);

    await apps.getByRole('button', { name: 'Supprimer Google Chat' }).click();
    await expect(apps.getByText('Google Chat', { exact: true })).toHaveCount(0);
  });

  test('agent IA : modèle et réflexion par usage, enregistrés', async ({ page }) => {
    await open(page, '/settings?section=agent');
    // Version and link to the project's website, discreet, at the bottom of Settings.
    await expect(page.getByText(/^Sténo \d+\.\d+\.\d+ ·/)).toBeVisible();
    await expect(page.getByRole('link', { name: 'getsteno.app' })).toHaveAttribute('href', 'https://getsteno.app');
    await expect(page.getByText('Modèle par niveau')).toHaveCount(0);

    const defaults = page.getByRole('radiogroup', { name: 'Agent par défaut' });
    for (const n of ['Claude Code', 'Codex', 'Antigravity', 'Grok Build']) await expect(defaults.getByText(n, { exact: true })).toBeVisible();
    await expect(defaults.locator('[data-agent="claude-code"] .alogo svg')).toBeVisible();

    const card = page.getByRole('group', { name: 'Modèles et réflexion' });
    const rows = card.locator('[data-tier]');
    await expect(rows).toHaveCount(3);
    await expect(rows.nth(0)).toHaveAttribute('aria-label', 'Recherches et corrélation');
    await expect(rows.nth(1)).toHaveAttribute('aria-label', 'Compte rendu');
    await expect(rows.nth(2)).toHaveAttribute('aria-label', 'Notes et récapitulatifs');
    await expect(card.getByText(/Les recherches consomment le plus/)).toBeVisible();

    const pickAgent = async (row: ReturnType<Page['getByRole']>, name: string) => {
      await row.getByRole('button', { name: /^Agent : / }).click();
      await page.getByRole('listbox', { name: 'Agent' }).getByRole('option', { name, exact: true }).click();
      await expect(row.getByRole('button', { name: `Agent : ${name}` })).toBeVisible();
    };

    // Compte rendu : Claude Code / opus / Élevée (Claude ne liste pas ses modèles : saisie libre et alias).
    const summary = card.getByRole('group', { name: 'Compte rendu' });
    await expect(summary.getByRole('button', { name: 'Agent : Agent par défaut (Claude Code)' })).toBeVisible();
    await pickAgent(summary, 'Claude Code');
    await summary.getByRole('button', { name: 'opus', exact: true }).click();
    await expect(summary.getByLabel('Modèle', { exact: true })).toHaveValue('opus');
    await expect(summary.locator('span.sub', { hasText: 'alias : dernière version' })).toBeVisible();
    await summary.getByLabel('Réflexion').selectOption({ label: 'Élevée' });
    await summary.getByRole('button', { name: 'Tester' }).click();
    await expect(summary.getByRole('status')).toContainText('modèle opus, réflexion élevée');
    await expect(summary.getByRole('status')).toContainText('(1.2 s)');

    // Recherches : Grok / grok-4.7 / Moyenne (Grok liste ses modèles : liste déroulante).
    const search = card.getByRole('group', { name: 'Recherches et corrélation' });
    await pickAgent(search, 'Grok Build');
    const model = search.getByLabel('Modèle', { exact: true });
    await expect(model.locator('option', { hasText: 'grok-4.7' })).toHaveCount(1);
    await model.selectOption('grok-4.7');
    await search.getByLabel('Réflexion').selectOption({ label: 'Moyenne' });
    await expect(search.getByLabel('Réflexion').locator('option')).toHaveText(['Défaut', 'Basse', 'Moyenne', 'Élevée', 'Très élevée']);

    // Notes : Codex avec un modèle libre.
    const quick = card.getByRole('group', { name: 'Notes et récapitulatifs' });
    await pickAgent(quick, 'Codex');
    await quick.getByLabel('Modèle', { exact: true }).fill('gpt-maison-rapide');

    await page.getByRole('button', { name: 'Enregistrer' }).click();
    await expect(page.getByText('Réglages enregistrés.')).toBeVisible();
    await page.reload();

    await expect(summary.getByRole('button', { name: 'Agent : Claude Code' })).toBeVisible();
    await expect(summary.getByLabel('Modèle', { exact: true })).toHaveValue('opus');
    await expect(summary.getByLabel('Réflexion')).toHaveValue('high');
    await expect(search.getByRole('button', { name: 'Agent : Grok Build' })).toBeVisible();
    await expect(search.getByLabel('Modèle', { exact: true })).toHaveValue('grok-4.7');
    await expect(search.getByLabel('Réflexion')).toHaveValue('medium');
    await expect(quick.getByRole('button', { name: 'Agent : Codex' })).toBeVisible();
    await expect(quick.getByLabel('Modèle', { exact: true })).toHaveValue('gpt-maison-rapide');
    await expect(page.getByText('Modifications non enregistrées')).toHaveCount(0);
  });

  test('micro : choisir les AirPods, enregistrer, recharger ; micro débranché signalé', async ({ page }) => {
    await open(page, '/settings?section=audio');
    const mic = page.getByRole('radiogroup', { name: 'Micro' });
    await expect(mic.getByText('Micro par défaut du système (Micro du MacBook Pro)')).toBeVisible();
    await expect(mic.getByRole('radio')).toHaveCount(4);
    await expect(mic.getByRole('radio').first()).toBeChecked();
    await expect(page.getByText(/même pendant l’écoute/)).toBeVisible();
    await mic.getByText('AirPods Pro', { exact: true }).click();
    await expect(mic.locator('[data-device="AirPodsPro-UID:input"] input')).toBeChecked();
    await page.getByRole('button', { name: 'Enregistrer' }).click();
    await expect(page.getByText('Réglages enregistrés.')).toBeVisible();

    await page.reload();
    await expect(mic.locator('[data-device="AirPodsPro-UID:input"] input')).toBeChecked();
    await expect(page.getByText(/débranché/)).toHaveCount(0);

    // Débranchement simulé : avertissement discret, puis la puce dans En direct.
    await page.evaluate(() => (window as unknown as { __stenoMock: { unplug(id: string): void } }).__stenoMock.unplug('AirPodsPro-UID:input'));
    await mic.getByRole('button', { name: 'Rafraîchir' }).click();
    await expect(page.getByText('AirPods Pro — débranché, micro par défaut utilisé')).toBeVisible();
    await expect(mic.locator('[data-device="AirPodsPro-UID:input"]')).toHaveCount(0);

    await nav(page).getByRole('link', { name: 'En direct', exact: true }).click();
    await main(page).getByRole('button', { name: 'Démarrer l’écoute' }).click();
    await expect(main(page).getByText('micro par défaut', { exact: true })).toBeVisible();
    await main(page).getByRole('button', { name: 'Arrêter l’écoute' }).click();
  });

  test('voix : sortie du retour sonore', async ({ page }) => {
    await open(page, '/settings?section=voice');
    const out = page.getByLabel('Jouer sur');
    await expect(out).toBeVisible();
    await expect(out.locator('option')).toHaveText(['Sortie par défaut (AirPods Pro)', 'AirPods Pro', 'Haut-parleurs du MacBook Pro']);
    const fb = page.getByRole('radiogroup', { name: 'Retour sonore' });
    await fb.getByRole('radio', { name: 'Casque uniquement' }).click();
    await expect(page.getByText('Joué seulement si la sortie par défaut est un casque.')).toBeVisible();
    await out.selectOption({ label: 'Haut-parleurs du MacBook Pro' });
    await expect(page.getByText('Joué seulement si la sortie par défaut est un casque.')).toHaveCount(0);
    await fb.getByRole('radio', { name: 'Aucun' }).click();
    await expect(page.getByLabel('Jouer sur')).toHaveCount(0);
  });

  test('appearance radio group: arrow keys move the selection, Tab leaves the group (#296)', async ({ page }) => {
    await open(page, '/settings?section=profile');
    const look = page.getByRole('radiogroup', { name: 'Apparence' });
    await look.getByRole('radio', { name: 'Auto', exact: true }).focus();
    await page.keyboard.press('ArrowRight');
    const light = look.getByRole('radio', { name: 'Clair', exact: true });
    await expect(light).toBeFocused();
    await expect(light).toHaveAttribute('aria-checked', 'true');
    await page.keyboard.press('Tab');
    expect(await look.evaluate((g) => g.contains(document.activeElement))).toBe(false);
  });

  test('Actions / Decisions tabs: arrow keys switch the panel (#296)', async ({ page }) => {
    await open(page, '/actions');
    const tabs = page.getByRole('tablist', { name: 'Affichage' });
    await tabs.getByRole('tab', { name: 'Actions', exact: true }).focus();
    await page.keyboard.press('ArrowRight');
    const decisions = tabs.getByRole('tab', { name: 'Décisions', exact: true });
    await expect(decisions).toBeFocused();
    await expect(page.getByRole('tabpanel', { name: 'Décisions' })).toBeVisible();
  });

  test('agent IA : changer d’agent remet à vide ce qui n’existe plus', async ({ page }) => {
    await open(page, '/settings?section=agent');
    const card = page.getByRole('group', { name: 'Modèles et réflexion' });
    const pickAgent = async (row: ReturnType<Page['getByRole']>, name: string) => {
      await row.getByRole('button', { name: /^Agent : / }).click();
      await page.getByRole('listbox', { name: 'Agent' }).getByRole('option', { name, exact: true }).click();
      await expect(row.getByRole('button', { name: `Agent : ${name}` })).toBeVisible();
    };
    const search = card.getByRole('group', { name: 'Recherches et corrélation' });

    // Antigravity : modèle de sa liste et réflexion « Maximale ».
    await pickAgent(search, 'Antigravity');
    const model = search.getByLabel('Modèle', { exact: true });
    await expect(model.locator('option', { hasText: 'gemini-3.5-flash' })).toHaveCount(1);
    await model.selectOption('gemini-3.5-flash');
    await search.getByLabel('Réflexion').selectOption({ label: 'Maximale' });

    // Grok : le modèle d'Antigravity et « max » n'existent pas, remis à vide.
    await pickAgent(search, 'Grok Build');
    await expect(search.getByLabel('Modèle', { exact: true })).toHaveValue('');
    await expect(search.getByLabel('Réflexion')).toHaveValue('');

    // « Autre… » : saisie libre, gardée au changement d'agent ; l'effort commun aussi.
    await search.getByLabel('Modèle', { exact: true }).selectOption({ label: 'Autre…' });
    await search.getByLabel('Autre modèle').fill('grok-5-preview');
    await search.getByLabel('Réflexion').selectOption({ label: 'Élevée' });
    await pickAgent(search, 'Claude Code');
    await expect(search.getByLabel('Modèle', { exact: true })).toHaveValue('grok-5-preview');
    await expect(search.getByLabel('Réflexion')).toHaveValue('high');

    // Agent sans niveaux de réflexion : contrôle désactivé ; agent non installé sélectionnable mais marqué.
    await search.getByRole('button', { name: /^Agent : / }).click();
    await expect(page.getByRole('option', { name: /Gemini CLI/ })).toContainText('non installé');
    await page.getByRole('option', { name: /Gemini CLI/ }).click();
    await expect(search.getByLabel('Réflexion')).toBeDisabled();
    await expect(search.getByLabel('Réflexion')).toHaveValue('');
    await expect(search.getByText('Non réglable pour cet agent.')).toBeVisible();
  });
});

test.describe('apps de visio', () => {
  test('un appel Slack simulé est proposé, jamais démarré seul', async ({ page }) => {
    await open(page, '/live');
    const live = main(page);
    await expect(live.getByText('Appel Teams détecté : Refinement ORION — sprint 48')).toBeVisible();
    await page.evaluate(() => (window as unknown as { __stenoMock: { call(a: string, t: string): boolean } }).__stenoMock.call('slack', 'Huddle dans #equipe-flotte'));
    await expect(live.getByText('Appel Slack détecté : Huddle dans #equipe-flotte')).toBeVisible();
    await expect(live.getByRole('button', { name: 'Démarrer l’écoute' })).toBeVisible();
    await expect(nav(page).getByText('Appel Slack détecté')).toBeVisible();
    await expect(live.getByText('Appel Teams détecté :')).toHaveCount(0);
    await page.waitForTimeout(1500);
    await expect(live.getByRole('region', { name: 'Transcription en direct' })).toHaveCount(0);

    // Démarrage manuel : la réunion garde l'app de l'appel.
    await live.getByRole('button', { name: 'Démarrer l’écoute' }).click();
    await expect(live.getByRole('heading', { name: 'Huddle dans #equipe-flotte' })).toBeVisible();
    await expect(live.getByRole('meter', { name: 'Slack' })).toBeVisible();
    await live.getByRole('button', { name: 'Arrêter l’écoute' }).click();
    // L'arrêt ouvre la page de la réunion et la fenêtre : « Rédiger maintenant ».
    await stopWindow(page).getByRole('button', { name: 'Rédiger maintenant' }).click();
    await expect(page.locator('article.report')).toBeVisible({ timeout: 8000 });
    await open(page, '/live');
    await expect(live.getByText('Appel Slack détecté : Huddle dans #equipe-flotte')).toBeVisible({ timeout: 8000 });
  });

  test('navigateur : libellé et avertissement', async ({ page }) => {
    await open(page, '/settings?section=audio');
    await page.getByLabel('Surveiller Navigateur (Google Meet…)').check();
    await page.getByRole('button', { name: 'Enregistrer' }).click();
    await expect(page.getByText('Réglages enregistrés.')).toBeVisible();
    await page.evaluate(() => (window as unknown as { __stenoMock: { call(a: string, t: string): boolean } }).__stenoMock.call('browser', 'Meet — Point hebdo'));
    await nav(page).getByRole('link', { name: 'En direct', exact: true }).click();
    await expect(main(page).getByText('Appel détecté dans le navigateur : Meet — Point hebdo')).toBeVisible();
    await expect(main(page).getByText(/tout le son du navigateur sera capté, y compris les autres onglets/)).toBeVisible();
  });

  test('puce de l’app dans la liste et le détail', async ({ page }) => {
    await open(page);
    const list = page.getByRole('region', { name: 'Liste des réunions' });
    const huddle = list.getByRole('link', { name: /Huddle #equipe-flotte/ });
    await expect(huddle.getByText('Slack', { exact: true })).toBeVisible();
    await expect(list.getByRole('link', { name: /Revue d'architecture/ }).getByText('Zoom', { exact: true })).toBeVisible();
    await expect(list.getByRole('link', { name: /Point incident ms-pricing/ }).locator('.pill.app')).toHaveCount(0);
    await huddle.click();
    const detail = page.getByRole('region', { name: 'Détail de la réunion' });
    await expect(detail.getByRole('heading', { name: 'Huddle #equipe-flotte' })).toBeVisible();
    await expect(detail.getByTitle('Appel Slack')).toBeVisible();
  });
});

test('assistant de premier lancement', async ({ page }) => {
  await page.goto('/#/onboarding');
  await expect(page.getByRole('heading', { name: 'Permissions macOS' })).toBeVisible();
  const perms = page.locator('.perms');
  await expect(perms.getByText('Accessibilité', { exact: true })).toBeVisible();
  // Droit refusé : bouton vers la bonne page des Réglages Système ; pas encore demandé : « Autoriser ».
  await expect(perms.locator('li.denied').getByRole('button', { name: 'Ouvrir les Réglages Système' })).toBeVisible();
  await expect(perms.locator('li.unknown').getByRole('button', { name: 'Autoriser' })).toBeVisible();
  // Launch at login is asked here, ticked by default (#406).
  await expect(page.getByRole('switch', { name: 'Ouvrir Sténo à l’ouverture de session' })).toBeChecked();
  await page.getByRole('button', { name: 'Suivant' }).click();
  await expect(page.getByRole('heading', { name: 'Agent IA' })).toBeVisible();
  // Changing step moves the focus to the new step's heading (#298), even when the button pressed
  // disappears (« Précédent » on the second step).
  await expect(page.getByRole('heading', { level: 1, name: 'Agent IA' })).toBeFocused();
  await page.getByRole('button', { name: 'Précédent' }).click();
  await expect(page.getByRole('heading', { level: 1, name: 'Permissions macOS' })).toBeFocused();
  await page.getByRole('button', { name: 'Suivant' }).click();
  await expect(page.getByRole('heading', { level: 1, name: 'Agent IA' })).toBeFocused();
  const agents = page.getByRole('radiogroup', { name: 'Agent IA' });
  for (const n of ['Claude Code', 'Codex', 'Antigravity', 'Grok Build']) await expect(agents.getByText(n, { exact: true })).toBeVisible();
  await expect(agents.locator('.alogo svg')).toHaveCount(4);
  // D-002: choosing an agent that can read the disk warns, without blocking; Claude Code does not.
  const warning = page.locator('[data-disk-warning]');
  await expect(warning).toHaveCount(0);
  await agents.getByText('Codex', { exact: true }).click();
  await expect(warning).toContainText('cet agent peut lire les fichiers de votre ordinateur');
  // D-008: Antigravity may write files despite the read-only settings: a second warning.
  await agents.getByText('Antigravity', { exact: true }).click();
  await expect(page.locator('[data-write-warning]')).toContainText('Antigravity : cet agent peut écrire des fichiers sur votre ordinateur');
  await agents.getByText('Claude Code', { exact: true }).click();
  await expect(warning).toHaveCount(0);
  await expect(page.locator('[data-write-warning]')).toHaveCount(0);
  await expect(page.getByRole('link', { name: 'Choisir les modèles plus tard dans Réglages' })).toBeVisible();
  await page.getByRole('button', { name: 'Tester l’agent' }).click();
  await expect(page.getByText(/a répondu « OK »/)).toBeVisible();
  await page.getByRole('button', { name: 'Suivant' }).click();
  await expect(page.getByRole('heading', { name: 'Dépôts lisibles' })).toBeVisible();
  await page.getByRole('button', { name: 'Suivant' }).click();
  await expect(page.getByRole('heading', { name: 'Connecteurs' })).toBeVisible();
  await expect(page.getByText('atlassian')).toBeVisible();
  await expect(page.getByText('Connexion requise', { exact: true })).toBeVisible();
  await expect(page.getByText('needs_auth')).toHaveCount(0);
  await expect(page.getByText(/connecteur masqué/)).toBeVisible();
  await page.getByRole('button', { name: 'Suivant' }).click();
  await expect(page.getByRole('heading', { name: 'Mot d’appel' })).toBeVisible();
  await expect(page.getByText(/arrête l’écoute/)).toBeVisible();
  await page.getByRole('button', { name: 'Suivant' }).click();
  await expect(page.getByRole('heading', { name: 'Corrélation' })).toBeVisible();
  await page.getByRole('button', { name: 'Précédent' }).click();
  await expect(page.getByRole('heading', { name: 'Mot d’appel' })).toBeVisible();
  await page.getByRole('button', { name: 'Suivant' }).click();
  await page.getByRole('button', { name: 'Terminer' }).click();
  await expect(page.getByText('Sténo est prêt.')).toBeVisible();
  await expect(page).toHaveURL(/#\/meetings/);
});

test.describe('panneau de barre de menu', () => {
  test.use({ viewport: { width: 360, height: 520 } });

  test('propose de démarrer, puis rappelle comment arrêter', async ({ page }) => {
    await page.goto('/#/tray');
    await expect(page.getByText('N’écoute pas', { exact: true })).toBeVisible();
    await expect(page.getByText('Appel Teams détecté :')).toBeVisible();
    await expect(page.getByText('Refinement ORION — sprint 48')).toBeVisible();
    await expect(page.getByText('Dernières réponses')).toBeVisible();
    await page.getByRole('button', { name: 'Démarrer l’écoute' }).click();
    await expect(page.getByRole('button', { name: 'Arrêter l’écoute' })).toBeVisible();
    await expect(page.getByText('Pour arrêter : bouton, ⌃⌥S, ou dites « Sténo, arrête l’écoute »')).toBeVisible();
    await expect(page.getByText('Appel Teams détecté :')).toHaveCount(0);

    await page.getByLabel('Demande rapide').fill('cherche le runbook de ms-pricing');
    await page.getByLabel('Demande rapide').press('Enter');
    await expect(page.locator('.recent').getByText('cherche le runbook de ms-pricing')).toBeVisible();

    await page.getByRole('button', { name: 'Arrêter l’écoute' }).click();
    await expect(page.getByText('Fin de l’écoute…')).toBeVisible();
    // The main window did not exist at the stop: it shows the window once it opens.
    await page.getByRole('button', { name: 'Ouvrir Sténo' }).click();
    await expect(stopWindow(page)).toBeVisible();
    await expect(page).toHaveURL(/#\/meetings\/./);
  });

  // Started from the panel, the main window may never open: the reminder must show here too (#453).
  for (const action of ['Copier le message', 'Masquer le rappel']) {
    test(`consent reminder: “${action}” hides it in the panel and on the Live screen (#453)`, async ({ page }) => {
      await page.goto('/#/tray');
      await page.getByRole('button', { name: 'Démarrer l’écoute' }).click();
      const reminder = page.getByText('Prévenez les participants que la réunion est transcrite.');
      await expect(reminder).toBeVisible();
      await expect(page.getByRole('button', { name: 'Copier le message' })).toBeVisible();
      await page.getByRole('button', { name: action, exact: true }).click();
      await expect(reminder).toHaveCount(0);
      // Same page, so the fake backend keeps the meeting live.
      await page.setViewportSize({ width: 1440, height: 900 });
      await page.evaluate(() => (location.hash = '#/live'));
      await expect(main(page).getByRole('button', { name: 'Arrêter l’écoute' })).toBeVisible();
      await expect(reminder).toHaveCount(0);
    });
  }

  test('consent reminder hidden on the Live screen stays hidden in the panel (#453)', async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/#/live');
    await page.getByRole('button', { name: 'Démarrer l’écoute' }).first().click();
    const reminder = page.getByText('Prévenez les participants que la réunion est transcrite.');
    await expect(reminder).toBeVisible();
    await page.getByRole('button', { name: 'Masquer le rappel' }).click();
    await expect(reminder).toHaveCount(0);
    await page.setViewportSize({ width: 360, height: 520 });
    await page.evaluate(() => (location.hash = '#/tray'));
    await expect(page.locator('.tray').getByRole('button', { name: 'Arrêter l’écoute' })).toBeVisible();
    await expect(reminder).toHaveCount(0);
  });
});

test.describe('thème sombre', () => {
  test.use({ colorScheme: 'dark' });

  test('suit le réglage du système', async ({ page }) => {
    await open(page, '/meetings/daily-orion');
    const bg = await page.evaluate(() => getComputedStyle(document.body).backgroundColor);
    expect(bg).toBe('rgb(23, 25, 31)');
    const text = await page.evaluate(() => getComputedStyle(document.body).color);
    expect(text).toBe('rgb(236, 235, 231)');
    const surface = await page.getByRole('region', { name: 'Détail de la réunion' }).evaluate((el) => getComputedStyle(el).backgroundColor);
    expect(surface).toBe('rgb(30, 33, 41)');
  });

  test('clair par défaut', async ({ browser }) => {
    const ctx = await browser.newContext({ colorScheme: 'light' });
    const page = await ctx.newPage();
    await page.goto(test.info().project.use.baseURL + '/#/meetings');
    await expect(page.locator('body')).toHaveCSS('background-color', 'rgb(247, 246, 243)');
    await ctx.close();
  });
});


test('contexte, documents et format perso pendant la réunion ; arrêt en un clic', async ({ page }) => {
  await open(page, '/live');
  await nav(page).getByRole('button', { name: 'Démarrer l’écoute' }).click();
  const live = main(page);
  await live.getByRole('button', { name: 'Contexte' }).click();
  const dlg = page.getByRole('dialog', { name: 'Contexte du compte rendu' });
  await expect(dlg).toBeVisible();
  await expect(dlg).toHaveAccessibleDescription('Pris en compte à la rédaction du compte rendu, après la réunion.');
  await dlg.getByLabel('Contexte').fill('Point Nova : surveiller la TVA belge.');
  await dlg.locator('input[type=file]').setInputFiles({ name: 'regles-tva.md', mimeType: 'text/markdown', buffer: Buffer.from('TVA Belgique : 19 %') });
  await expect(dlg.getByText('regles-tva.md')).toBeVisible();
  await dlg.locator('input[type=file]').setInputFiles({ name: 'photo.png', mimeType: 'image/png', buffer: Buffer.from('x') });
  await expect(page.getByText(/Format non pris en charge/)).toBeVisible();
  // Nouveau format perso, enregistré et sélectionné.
  await dlg.getByLabel('Format du compte rendu').selectOption('__new');
  await dlg.getByLabel('Nom du format').fill('Note COMEX bis');
  await dlg.getByLabel('Consignes du format').fill('Deux puces, ton exécutif.');
  await dlg.getByRole('button', { name: 'Enregistrer et utiliser' }).click();
  await expect(dlg.getByLabel('Format du compte rendu')).toHaveValue('perso-note-comex-bis');
  await dlg.getByRole('button', { name: 'Terminé' }).click();
  await expect(dlg).toBeHidden();
  // Réouverture : tout est conservé.
  await live.getByRole('button', { name: 'Contexte' }).click();
  await expect(dlg.getByLabel('Contexte')).toHaveValue('Point Nova : surveiller la TVA belge.');
  await dlg.getByRole('button', { name: 'Terminé' }).click();
  // The stop is immediate; the window comes after it, with what was prepared during the meeting.
  await live.getByRole('button', { name: 'Arrêter l’écoute' }).click();
  const ended = stopWindow(page);
  await expect(ended).toBeVisible();
  await expect(nav(page).getByRole('button', { name: 'Démarrer l’écoute' })).toBeVisible();
  await expect(ended).toHaveAccessibleDescription(/^L’écoute est arrêtée\. Rien n’est obligatoire/);
  await expect(ended.getByLabel('Contexte')).toHaveValue('Point Nova : surveiller la TVA belge.');
  await expect(ended.getByText('regles-tva.md')).toBeVisible();
  // What the window changes shows on the meeting page behind it once it closes.
  await ended.getByLabel('Contexte').fill('Point Nova : TVA belge corrigée.');
  await ended.getByRole('button', { name: 'Plus tard' }).click();
  await expect(main(page).getByLabel('Contexte', { exact: false })).toHaveValue('Point Nova : TVA belge corrigée.');
});

test('window after a stop: Enter writes nothing, and it can be turned off', async ({ page }) => {
  await open(page, '/live');
  await nav(page).getByRole('button', { name: 'Démarrer l’écoute' }).click();
  // The sidebar button, from another screen, opens it too (#478).
  await nav(page).getByRole('link', { name: 'Réunions', exact: true }).click();
  await nav(page).getByRole('button', { name: 'Arrêter l’écoute' }).click();
  const dlg = stopWindow(page);
  await expect(dlg.getByRole('button', { name: 'Plus tard' })).toBeFocused();
  await expect(dlg.getByRole('button', { name: 'Continuer l’écoute' })).toHaveCount(0);
  await dlg.getByLabel('Ne plus proposer').check();
  await dlg.getByRole('button', { name: 'Plus tard' }).focus();
  await page.keyboard.press('Enter');
  await expect(dlg).toBeHidden();
  await expect(main(page).getByRole('button', { name: 'Générer le compte rendu', exact: true })).toBeVisible();
  // "Ne plus proposer": the next stop shows no window.
  await nav(page).getByRole('button', { name: 'Démarrer l’écoute' }).click();
  await nav(page).getByRole('button', { name: 'Arrêter l’écoute' }).click();
  await expect(nav(page).getByRole('button', { name: 'Démarrer l’écoute' })).toBeVisible({ timeout: 8000 });
  await expect(page.getByRole('dialog')).toHaveCount(0);
});

test('a meeting stopped by mistake is resumed, from the window or from its page', async ({ page }) => {
  await open(page, '/live');
  const live = main(page);
  await live.getByRole('button', { name: 'Démarrer l’écoute' }).click();
  await expect(live.getByText('On attaque le ticket APP-1260')).toBeVisible({ timeout: 8000 });
  await live.getByRole('button', { name: 'Arrêter l’écoute' }).click();
  await stopWindow(page).getByRole('button', { name: 'Reprendre l’écoute' }).click();
  // The same meeting, with what was already said.
  await expect(page).toHaveURL(/#\/live$/);
  await expect(live.getByRole('button', { name: 'Arrêter l’écoute' })).toBeVisible();
  await expect(live.getByText('On attaque le ticket APP-1260')).toBeVisible();

  await live.getByRole('button', { name: 'Arrêter l’écoute' }).click();
  await stopWindow(page).getByRole('button', { name: 'Plus tard' }).click();
  await main(page).getByRole('button', { name: 'Reprendre l’écoute' }).click();
  await expect(live.getByRole('button', { name: 'Arrêter l’écoute' })).toBeVisible();
  await live.getByRole('button', { name: 'Arrêter l’écoute' }).click();
  await stopWindow(page).getByRole('button', { name: 'Plus tard' }).click();

  // Another meeting starts: the earlier one can no longer be resumed.
  await expect(main(page).getByRole('button', { name: 'Reprendre l’écoute' })).toBeVisible();
  const earlier = new URL(page.url()).hash;
  await nav(page).getByRole('button', { name: 'Démarrer l’écoute' }).click();
  await expect(nav(page).getByRole('button', { name: 'Arrêter l’écoute' })).toBeVisible();
  await page.evaluate((hash) => (location.hash = hash), earlier);
  await expect(page.getByRole('region', { name: 'Détail de la réunion' }).getByRole('tablist')).toBeVisible();
  await expect(main(page).getByRole('button', { name: 'Reprendre l’écoute' })).toHaveCount(0);
});

test('réglages : formats de compte rendu perso', async ({ page }) => {
  await open(page, '/settings?section=reports');
  await expect(page.getByLabel('Format par défaut')).toHaveValue('standard');
  await expect(page.getByLabel('Nom du format').first()).toHaveValue('Note COMEX');
  await page.getByRole('button', { name: 'Nouveau format' }).click();
  await page.getByLabel('Nom du format').last().fill('Résumé exécutif');
  await page.getByLabel(/Consignes du format/).last().fill('Cinq lignes au plus.');
  await page.getByRole('button', { name: 'Enregistrer' }).click();
  await expect(page.getByLabel('Format par défaut').locator('option', { hasText: 'Résumé exécutif' })).toHaveCount(1);
  await page.getByLabel('Format par défaut').selectOption({ label: 'Mail de synthèse' });
  await page.getByRole('button', { name: 'Enregistrer' }).click();
  await expect(page.getByLabel('Format par défaut')).toHaveValue('mail');
});

test('mises à jour : nouvelle version signalée, installée puis redémarrage', async ({ page }) => {
  await open(page, '/meetings');
  const badge = nav(page).getByRole('link', { name: 'Sténo 0.2.0 est disponible' });
  await expect(badge).toBeVisible();
  await badge.click();
  await expect(page.getByText('Version installée :')).toContainText('0.1.0');
  await expect(page.getByText('Contexte et documents dans le compte rendu')).toBeVisible();
  await page.getByRole('button', { name: 'Installer 0.2.0' }).click();
  const restart = nav(page).getByRole('button', { name: /Redémarrer pour passer à 0.2.0/ });
  await expect(restart).toBeVisible({ timeout: 8000 });
  await restart.click();
  await expect(page.getByText('Version installée :')).toContainText('0.2.0');
  await expect(nav(page).getByText(/0\.2\.0/)).toHaveCount(0);
});

test('Settings → Profile: launch at login can be turned off', async ({ page }) => {
  await open(page, '/settings?section=profile');
  const login = page.getByRole('switch', { name: 'Ouvrir Sténo à l’ouverture de session' });
  await expect(login).toBeChecked();
  await login.uncheck();
  await page.getByRole('button', { name: 'Enregistrer' }).click();
  await expect(page.getByRole('button', { name: 'Enregistrer' })).toBeDisabled();
  // Read back from the backend.
  await nav(page).getByRole('link', { name: 'Réunions', exact: true }).click();
  await open(page, '/settings?section=profile');
  await expect(page.getByRole('switch', { name: 'Ouvrir Sténo à l’ouverture de session' })).not.toBeChecked();
});

test('interface en anglais : Réglages → Profil → Langue', async ({ page }) => {
  await open(page, '/settings?section=profile');
  await page.getByLabel('Langue').selectOption('en');
  await page.getByRole('button', { name: 'Enregistrer' }).click();
  const enNav = page.getByRole('navigation', { name: 'Main navigation' });
  await expect(enNav.getByRole('link', { name: 'Meetings', exact: true })).toBeVisible();
  await expect(enNav.getByRole('link', { name: 'Settings', exact: true })).toBeVisible();
  await enNav.getByRole('link', { name: 'Meetings', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Meetings', exact: true })).toBeVisible();
  // Retour au français (la langue choisie est conservée au rechargement).
  await enNav.getByRole('link', { name: 'Settings', exact: true }).click();
  await page.getByRole('button', { name: 'Profile' }).or(page.getByRole('link', { name: 'Profile' })).first().click();
  await page.getByLabel('Language').selectOption('fr');
  await page.getByRole('button', { name: 'Save' }).click();
  await expect(nav(page).getByRole('link', { name: 'Réunions', exact: true })).toBeVisible();
});

test('English interface: the stop hint and the voice stop command are in English (#443)', async ({ page }) => {
  await open(page, '/settings?section=profile');
  await page.getByLabel('Langue').selectOption('en');
  await page.getByRole('button', { name: 'Enregistrer' }).click();
  const enNav = page.getByRole('navigation', { name: 'Main navigation' });
  await expect(enNav.getByRole('link', { name: 'Meetings', exact: true })).toBeVisible();
  await page.goto('/#/live');
  const live = main(page);
  await live.getByRole('button', { name: 'Start listening' }).click();
  await expect(live.getByText('To stop: button, ⌃⌥S, or say “Sténo, stop listening”')).toBeVisible();
  await page.evaluate(() => (window as unknown as { __stenoMock: { say(t: string): boolean } }).__stenoMock.say('Sténo, stop listening.'));
  await expect(live.getByRole('button', { name: 'Stop listening' })).toHaveCount(0);
});

test('leaving Settings with unsaved changes asks first (#470)', async ({ page }) => {
  await open(page, '/settings?section=profile');
  const role = page.getByLabel('Rôle', { exact: true });
  const saved = await role.inputValue();
  await role.fill('Architecte des nuages');
  const ask = page.getByRole('dialog', { name: 'Enregistrer les modifications des réglages ?' });

  await nav(page).getByRole('link', { name: 'Réunions', exact: true }).click();
  await expect(ask).toBeVisible();
  await expect(page).toHaveURL(/#\/settings\?section=profile$/);
  // The message is the dialog's description, not only visible text (#294).
  await expect(ask).toHaveAccessibleDescription('Si vous quittez les réglages sans les enregistrer, vos modifications seront perdues.');
  await ask.getByRole('button', { name: 'Annuler', exact: true }).click();
  await expect(ask).toHaveCount(0);
  await expect(role).toHaveValue('Architecte des nuages');

  await page.locator('body').press('ControlOrMeta+1');
  await ask.getByRole('button', { name: 'Ne pas enregistrer', exact: true }).click();
  await expect(page).toHaveURL(/#\/meetings$/);
  await nav(page).getByRole('link', { name: 'Réglages', exact: true }).click();
  await page.getByRole('link', { name: 'Profil', exact: true }).click();
  await expect(role).toHaveValue(saved);
});

test('phase 3 : réunion du calendrier préparée avec l’IA puis démarrée', async ({ page }) => {
  await open(page, '/meetings');
  const list = page.getByRole('region', { name: 'Liste des réunions' });
  await expect(list.getByRole('heading', { name: 'À venir' })).toBeVisible();
  const ev = list.locator('.mitem.event', { hasText: 'Revue Nova — v2' });
  await expect(ev.getByText('2 invités')).toBeVisible();
  await ev.getByRole('button', { name: 'Préparer' }).click();

  const detail = page.getByRole('region', { name: 'Détail de la réunion' });
  await expect(detail.getByRole('heading', { name: 'Revue Nova — v2' })).toBeVisible();
  await expect(detail.getByText('Réunion prévue')).toBeVisible();
  await expect(detail.getByText('Inès Martin')).toBeVisible();
  await expect(detail.getByText('Paul Durand')).toBeVisible();
  await expect(detail.getByLabel('Contexte')).toHaveValue(/Ordre du jour : périmètre de la v2/);

  // Participant ajouté à la main.
  await detail.getByLabel('Nom du participant').fill('Sophie Bernard');
  await detail.getByRole('button', { name: 'Ajouter', exact: true }).click();
  await expect(detail.getByText('Sophie Bernard')).toBeVisible();

  // Préparation guidée.
  await detail.getByRole('button', { name: 'Préparer avec l’IA' }).click();
  await detail.getByLabel('Quel est l’objectif principal de cette réunion ?').fill('Valider la date de sortie de la v2');
  await detail.getByRole('button', { name: 'Rédiger le contexte' }).click();
  await expect(detail.getByLabel('Contexte')).toHaveValue(/Valider la date de sortie de la v2/);

  // La réunion n'apparaît plus comme événement libre : elle est prévue.
  await expect(list.locator('.mitem.planned', { hasText: 'Revue Nova — v2' })).toBeVisible();
  await expect(list.locator('.mitem.event', { hasText: 'Revue Nova — v2' })).toHaveCount(0);

  // Démarrage : l'écoute reprend la réunion prévue.
  await detail.getByRole('button', { name: 'Démarrer l’écoute' }).click();
  await expect(main(page).getByRole('heading', { name: 'Revue Nova — v2' })).toBeVisible();
  await main(page).getByRole('button', { name: 'Arrêter l’écoute' }).click();
});

test('phase 3 : prévoir une réunion à la main', async ({ page }) => {
  await open(page, '/meetings');
  await page.getByRole('button', { name: 'Prévoir' }).click();
  const dlg = page.getByRole('dialog', { name: 'Prévoir une réunion' });
  await dlg.getByLabel('Titre de la réunion').fill('Atelier tarifs');
  await dlg.getByRole('button', { name: 'Prévoir' }).click();
  await expect(page.getByRole('region', { name: 'Détail de la réunion' }).getByRole('heading', { name: 'Atelier tarifs' })).toBeVisible();
  await expect(page.getByRole('region', { name: 'Liste des réunions' }).locator('.mitem.planned', { hasText: 'Atelier tarifs' })).toBeVisible();
});

// Linux (`?platform=linux` force la plateforme ; le faux backend renvoie alors un état Linux :
// serveur son, session Wayland, commande de l'app).
test.describe('Linux', () => {
  test('assistant : son et raccourcis du bureau, sans permissions macOS', async ({ page }) => {
    await page.goto('/?platform=linux#/onboarding');
    await expect(page.getByRole('heading', { name: 'Son et raccourcis' })).toBeVisible();
    await expect(page.getByRole('heading', { name: 'Permissions macOS' })).toHaveCount(0);
    const perms = page.locator('.perms');
    await expect(perms.getByText('PulseAudio (on PipeWire 1.0.5)')).toBeVisible();
    await expect(perms.getByText('Audio des apps', { exact: true })).toBeVisible();
    await expect(perms.getByText('Accessibilité', { exact: true })).toHaveCount(0);
    await expect(perms.getByRole('button', { name: 'Ouvrir les Réglages Système' })).toHaveCount(0);
    await expect(perms.getByRole('button', { name: 'Réglages du son' }).first()).toBeVisible();
    // Wayland : commandes à lier dans les raccourcis personnalisés de GNOME.
    await expect(page.getByText(/Session Wayland/)).toBeVisible();
    await expect(page.getByText('/usr/bin/steno-app --toggle')).toBeVisible();
    await expect(page.getByText('/usr/bin/steno-app --aside')).toBeVisible();
    await expect(page.getByText('/usr/bin/steno-app --note')).toBeVisible();
    await page.getByRole('button', { name: 'Suivant' }).click();
    await expect(page.getByRole('heading', { name: 'Agent IA' })).toBeVisible();
  });

  test('réglages : apps de visio par programme, sans FaceTime ; section Son et raccourcis', async ({ page }) => {
    await page.goto('/?platform=linux#/settings?section=audio');
    const apps = page.getByRole('group', { name: 'Apps de visio' });
    await expect(apps.getByText(/teams-for-linux/)).toBeVisible();
    await expect(apps.getByText('FaceTime')).toHaveCount(0);
    await apps.getByRole('button', { name: 'Ajouter une app' }).click();
    await apps.getByLabel('Nom').fill('Jitsi');
    await apps.getByLabel('Programme ou identifiant Flatpak').fill('jitsi-meet, org.jitsi.jitsi-meet');
    await apps.getByRole('button', { name: 'Ajouter', exact: true }).click();
    await expect(apps.getByText('jitsi-meet · org.jitsi.jitsi-meet')).toBeVisible();
    await expect(page.getByText('/usr/bin/steno-app --toggle')).toBeVisible();

    await page.goto('/?platform=linux#/settings?section=permissions');
    await expect(page.getByRole('heading', { name: 'Son et raccourcis' })).toBeVisible();
    await expect(page.getByText('/usr/bin/steno-app --show')).toBeVisible();
  });

  test('settings: on X11, Permissions says the global shortcuts work (#418)', async ({ page }) => {
    await page.goto('/?platform=linux&session=x11#/settings?section=permissions');
    await expect(page.getByText(/Les raccourcis globaux de Sténo fonctionnent\./)).toBeVisible();
    await expect(page.getByText(/Raccourcis globaux indisponibles/)).toHaveCount(0);
    await expect(page.getByText('/usr/bin/steno-app --toggle')).toBeVisible();
  });
});

// Windows (`?platform=windows`, issue #998): no screen talks about macOS, the Mac, System
// Settings, the menu bar, the notch, the Dock or the Finder.
const MAC_WORDING = /macOS|Réglages Système|barre des menus|barre de menus|encoche|\bDock\b|Finder|\bdu Mac\b|\ble Mac\b|⌘/;

async function expectNoMacWording(page: Page, where: string) {
  const text = (await page.locator('body').textContent()) ?? '';
  expect(text.match(MAC_WORDING)?.[0], `${where}: ${text.match(new RegExp(`.{0,80}${MAC_WORDING.source}.{0,80}`))?.[0]}`).toBeUndefined();
}

test.describe('Windows', () => {
  test('onboarding: microphone and sound, Windows Settings, no macOS wording', async ({ page }) => {
    await page.goto('/?platform=windows#/onboarding');
    await expect(page.getByRole('heading', { name: 'Micro et son' })).toBeVisible();
    await expect(page.getByRole('heading', { name: 'Permissions macOS' })).toHaveCount(0);
    const perms = page.locator('.perms');
    await expect(perms.getByText('Audio des apps', { exact: true })).toBeVisible();
    await expect(perms.getByText('Accessibilité', { exact: true })).toHaveCount(0);
    await expect(perms.getByText('Calendriers', { exact: true })).toHaveCount(0);
    await expect(perms.getByRole('button', { name: 'Paramètres de confidentialité' })).toBeVisible();
    await expect(perms.getByRole('button', { name: 'Paramètres du son' })).toBeVisible();
    let step = 1;
    for (; step <= 6; step++) {
      await expect(page.getByText(`Étape ${step} sur 6`)).toBeVisible();
      await expectNoMacWording(page, `onboarding step ${step}`);
      const next = page.getByRole('button', { name: 'Suivant' });
      if (!(await next.isVisible()) || !(await next.isEnabled())) break;
      await next.click();
    }
    expect(step).toBe(6);
  });

  test('settings: every section without macOS wording; call apps are programs', async ({ page }) => {
    for (const section of ['agent', 'repos', 'connectors', 'correlation', 'reports', 'voice', 'audio', 'permissions', 'privacy', 'updates', 'profile', 'import']) {
      await page.goto(`/?platform=windows#/settings?section=${section}`);
      await expect(page.locator('.credit')).toBeVisible();
      await expect(page.locator('.skel')).toHaveCount(0);
      await expectNoMacWording(page, `settings ${section}`);
    }
    await page.goto('/?platform=windows#/settings?section=permissions');
    await expect(page.getByRole('heading', { name: 'Micro et son' })).toBeVisible();

    await page.goto('/?platform=windows#/settings?section=audio');
    const apps = page.getByRole('group', { name: 'Apps de visio' });
    await expect(apps.getByText(/ms-teams/)).toBeVisible();
    await expect(apps.getByText('FaceTime')).toHaveCount(0);
    await apps.getByRole('button', { name: 'Ajouter une app' }).click();
    await apps.getByLabel('Nom').fill('Jitsi');
    await apps.getByLabel('Programme', { exact: true }).fill('jitsi-meet.exe');
    await apps.getByRole('button', { name: 'Ajouter', exact: true }).click();
    await expect(apps.getByText('jitsi-meet.exe', { exact: true })).toBeVisible();
    // The end-of-meeting model only takes French, English, Spanish and German, as on Linux.
    await expect(page.locator('#final-tr option', { hasText: 'Italien' })).toHaveCount(0);
  });

  test('meetings: no calendar access through System Settings', async ({ page }) => {
    await page.goto('/?platform=windows#/meetings');
    await expect(page.getByRole('region', { name: 'Liste des réunions' })).toBeVisible();
    await expect(page.getByRole('button', { name: /calendrier/ })).toHaveCount(0);
    await expectNoMacWording(page, 'meetings');
  });
});

test.describe('Linux : panneau de la barre d’état', () => {
  test.use({ viewport: { width: 360, height: 520 } });

  // The mock reports Wayland, where the app's global shortcuts do nothing: none is advertised (#420).
  test('Wayland: the stop hint does not name the global shortcut', async ({ page }) => {
    await page.goto('/?platform=linux#/tray');
    await page.getByRole('button', { name: 'Démarrer l’écoute' }).click();
    await expect(page.getByText('Pour arrêter : bouton, ou dites « Sténo, arrête l’écoute »', { exact: true })).toBeVisible();
    await expect(page.getByText(/Ctrl\+Alt\+S/)).toHaveCount(0);
  });
});

test('Sténo dans votre agent : la raison d’un échec de déclaration du serveur MCP est affichée', async ({ page }) => {
  await page.goto('/?mcpError#/settings?section=agent');
  await page.getByRole('button', { name: 'Installer', exact: true }).click();
  await expect(page.getByText('Claude Code a répondu : error: unknown option \'--scope\'')).toBeVisible();
  await expect(page.getByText('non déclaré')).toBeVisible();
  await expect(page.getByText('à jour').first()).toBeVisible();
});

test('Sténo dans votre agent : un serveur MCP qui lance une ancienne CLI est réparé, OpenCode à la main', async ({ page }) => {
  await page.goto('/?mcpStale#/settings?section=agent');
  await expect(page.getByText('déclaré avec une autre commande')).toBeVisible();
  await expect(page.getByText('Il lance « /opt/old/steno mcp » au lieu de « ~/.local/bin/steno mcp »')).toBeVisible();
  await expect(page.getByText('à ajouter à la main')).toBeVisible();
  await page.getByRole('button', { name: 'Mettre à jour', exact: true }).click();
  await expect(page.getByText('déclaré avec une autre commande')).toBeHidden();
  await expect(page.getByRole('button', { name: 'Installé', exact: true })).toBeDisabled();
});

test.describe('projets', () => {
  test('agent du projet qui peut lire le disque : avertissement', async ({ page }) => {
    await open(page, '/projects/1?tab=settings');
    const detail = page.getByRole('region', { name: 'Détail du projet' });
    const agent = detail.getByRole('combobox', { name: 'Agent : Recherches et corrélation' });
    const warning = detail.locator('[data-disk-warning]');
    await agent.selectOption('claude-code');
    await expect(warning).toHaveCount(0);
    await agent.selectOption('grok');
    await expect(warning).toContainText('Grok Build : cet agent peut lire les fichiers de votre ordinateur');
    await agent.selectOption('');
    await expect(warning).toHaveCount(0);
  });

  test('page du projet, création, contexte de base et filtres', async ({ page }) => {
    await open(page, '/projects');
    const list = page.getByRole('region', { name: 'Liste des projets' });
    await list.getByRole('link', { name: /ORION/ }).click();
    await expect(page).toHaveURL(/#\/projects\/1/);
    const detail = page.getByRole('region', { name: 'Détail du projet' });
    await expect(detail.getByRole('heading', { name: 'ORION', exact: true })).toBeVisible();
    await expect(detail.getByRole('link', { name: /Daily ORION/ })).toBeVisible();
    await detail.getByRole('tab', { name: /Comptes rendus/ }).click();
    await expect(detail.locator('article').first()).toBeVisible();
    await detail.getByRole('tab', { name: /Actions/ }).click();
    await expect(detail.getByLabel('Fait : Ajouter la reprise sur erreur dans ms-booking')).toBeVisible();

    // Nouveau projet : nom, contexte de base, format.
    await page.getByRole('button', { name: 'Nouveau projet' }).click();
    await page.getByRole('dialog').getByLabel('Nom du projet').fill('Atlas');
    await page.getByRole('dialog').getByRole('button', { name: 'Créer' }).click();
    await expect(page).toHaveURL(/#\/projects\/3\?tab=context/);
    await expect(detail.getByRole('heading', { name: 'Atlas', exact: true })).toBeVisible();
    await detail.getByLabel('Contexte de base').fill('Migration Atlas : bascule prévue le 12 mars.');
    await detail.getByLabel('Format du compte rendu').selectOption('client');
    await expect(detail.getByText('Format : Point client')).toBeVisible();
    await detail.getByLabel('Langue des réunions').selectOption('en');
    await expect(detail.getByText('Langue : Anglais')).toBeVisible();

    // Rattacher une réunion depuis sa page, puis filtrer la liste des réunions.
    await open(page, '/meetings/huddle-equipe-flotte');
    await page.getByLabel('Projet de la réunion', { exact: true }).selectOption({ label: 'Atlas' });
    await expect(page.getByRole('link', { name: 'Ouvrir le projet' })).toBeVisible();
    await page.getByRole('button', { name: /Filtres/ }).click();
    await page.getByLabel('Projet', { exact: true }).selectOption({ label: 'Atlas' });
    const meetings = page.getByRole('region', { name: 'Liste des réunions' });
    await expect(meetings.locator('a.mitem')).toHaveCount(1);
    await expect(meetings.locator('a.mitem').first()).toContainText('Atlas');
    await expect(meetings.getByRole('status')).toHaveText('1 réunion trouvée');

    // Archiver : le projet sort de la liste par défaut.
    await open(page, '/projects/3');
    await page.getByRole('button', { name: 'Actions du projet' }).click();
    await page.getByRole('menuitem', { name: 'Archiver' }).click();
    await expect(list.getByRole('link', { name: /Atlas/ })).toBeVisible();
    await open(page, '/projects');
    await expect(list.getByRole('link', { name: /Atlas/ })).toHaveCount(0);
    await list.getByLabel(/Afficher le projet archivé/).check();
    await expect(list.getByRole('link', { name: /Atlas/ })).toBeVisible();
  });

  test('démarrer l’écoute dans un projet', async ({ page }) => {
    await open(page, '/live');
    await page.getByLabel('Projet de la réunion', { exact: true }).selectOption({ label: 'Brindille' });
    await page.getByRole('button', { name: 'Démarrer l’écoute' }).first().click();
    const live = main(page);
    await expect(live.getByLabel('Projet de la réunion', { exact: true })).toHaveValue('2');
  });
});

test.describe('projets suggérés', () => {
  test('créer un projet à partir des réunions récurrentes, ou ne plus le proposer', async ({ page }) => {
    await open(page, '/projects');
    const sugg = page.getByRole('region', { name: 'Projets suggérés' });
    await expect(sugg.getByText('Point hebdo Flotte', { exact: true })).toBeVisible();
    await expect(sugg.getByText(/2 réunions/)).toBeVisible();
    await sugg.getByRole('button', { name: 'Créer', exact: true }).click();
    const dlg = page.getByRole('dialog');
    await expect(dlg.getByLabel('Nom du projet')).toHaveValue('Point hebdo Flotte');
    await dlg.getByRole('checkbox').first().uncheck();
    await dlg.getByRole('button', { name: 'Créer avec 1 réunion' }).click();
    await expect(page).toHaveURL(/#\/projects\/3/);
    const detail = page.getByRole('region', { name: 'Détail du projet' });
    await expect(detail.getByRole('heading', { name: 'Point hebdo Flotte', exact: true })).toBeVisible();
    await expect(detail.getByRole('link', { name: /Point hebdo Flotte 30\/10/ })).toBeVisible();
    // Une seule réunion reste sans projet : plus de suggestion.
    await expect(sugg).toHaveCount(0);
  });

  test('ne plus proposer', async ({ page }) => {
    await open(page, '/projects');
    const sugg = page.getByRole('region', { name: 'Projets suggérés' });
    await sugg.getByRole('button', { name: 'Ne plus proposer « Point hebdo Flotte »' }).click();
    await expect(sugg).toHaveCount(0);
  });
});

test.describe('projet au démarrage', () => {
  test('présélectionné d’après le titre, puis proposé pendant l’écoute', async ({ page }) => {
    await open(page, '/live');
    // The fake backend starts with a detected Teams call, whose offer has no title field.
    await page.evaluate(() => (window as unknown as { __stenoMock: { teams(active: boolean): boolean } }).__stenoMock.teams(false));
    const live = main(page);
    const picker = live.getByLabel('Projet de la réunion', { exact: true });
    await live.getByLabel('Titre de la réunion').fill('Daily ORION');
    await expect(picker).toHaveValue('1');
    await expect(live.getByText('suggéré', { exact: true })).toBeVisible();
    // Choix à la main : sans projet ; la suggestion revient pendant l'écoute.
    await picker.selectOption('');
    await live.getByRole('button', { name: 'Démarrer l’écoute' }).first().click();
    await expect(live.getByText('Cette réunion fait-elle partie du projet « ORION » ?')).toBeVisible();
    await live.getByRole('button', { name: 'Ajouter au projet' }).click();
    await expect(live.getByLabel('Projet de la réunion', { exact: true })).toHaveValue('1');
    await expect(live.getByText('Cette réunion fait-elle partie du projet')).toHaveCount(0);
  });

  test('⌘K : démarrer l’écoute dans un projet', async ({ page }) => {
    await open(page);
    await page.locator('body').press('ControlOrMeta+k');
    const dlg = page.getByRole('dialog', { name: 'Palette de commandes' });
    await dlg.getByRole('combobox', { name: 'Rechercher une réunion ou une commande' }).fill('Brindille');
    await dlg.getByRole('option', { name: 'Démarrer l’écoute dans « Brindille »' }).click();
    await expect(page).toHaveURL(/#\/live/);
    await expect(main(page).getByLabel('Projet de la réunion', { exact: true })).toHaveValue('2');
  });
});

test.describe('panneau de barre de menu : projet', () => {
  test.use({ viewport: { width: 360, height: 520 } });

  test('démarrer dans un projet choisi', async ({ page }) => {
    await page.goto('/#/tray');
    await page.getByLabel('Projet de la réunion').selectOption({ label: 'Brindille' });
    await page.getByRole('button', { name: 'Démarrer l’écoute' }).click();
    await expect(page.getByRole('button', { name: 'Arrêter l’écoute' })).toBeVisible();
    await page.evaluate(() => (location.hash = '#/live'));
    await expect(main(page).getByLabel('Projet de la réunion', { exact: true })).toHaveValue('2');
  });
});

test.describe('réglages d’un projet', () => {
  test('dossiers, connecteurs, corrélation, conservation, confidentialité', async ({ page }) => {
    await open(page, '/projects/1?tab=settings');
    const detail = page.getByRole('region', { name: 'Détail du projet' });
    await detail.getByRole('radio', { name: 'Seulement ceux-ci :' }).first().check();
    const pricing = detail.getByRole('checkbox', { name: 'ms-pricing' });
    await expect(pricing).toBeChecked();
    await pricing.uncheck();
    await expect(pricing).not.toBeChecked();
    await expect(detail.getByRole('checkbox', { name: 'ms-booking' })).toBeChecked();
    // Only what is checked in Settings: the connector that cannot block its write tools is absent.
    await detail.getByRole('radio', { name: 'Seulement ceux-ci :' }).nth(1).check();
    await expect(detail.getByRole('checkbox', { name: 'atlassian' })).toBeVisible();
    await expect(detail.getByRole('checkbox', { name: 'slack' })).toHaveCount(0);
    // Agent per use: Codex for searches, with its own model and reasoning.
    await detail.getByLabel('Agent : Recherches et corrélation').selectOption('codex');
    await detail.getByLabel('Modèle : Recherches et corrélation').fill('gpt-5.5');
    await detail.getByLabel('Modèle : Recherches et corrélation').press('Tab');
    await detail.getByLabel('Réflexion : Recherches et corrélation').selectOption('high');
    await expect(detail.getByLabel('Agent : Recherches et corrélation')).toHaveValue('codex');
    await expect(detail.getByLabel('Modèle : Recherches et corrélation')).toHaveValue('gpt-5.5');
    await expect(detail.getByLabel('Agent : Compte rendu')).toHaveValue('');
    await detail.getByLabel('Corrélation', { exact: true }).selectOption('off');
    await detail.getByLabel('Conservation des transcriptions').selectOption('30');
    await expect(detail.getByLabel('Conservation des transcriptions')).toHaveValue('30');

    await detail.getByRole('checkbox', { name: 'Projet confidentiel' }).check();
    await page.getByRole('dialog').getByRole('button', { name: 'Rendre confidentiel' }).click();
    // Saved by the core (the text follows the saved project, not the box just ticked).
    await expect(detail.getByText(/Les réunions du projet sont confidentielles/)).toBeVisible();
    // Every change was kept, in order.
    await expect(detail.getByLabel('Modèle : Recherches et corrélation')).toHaveValue('gpt-5.5');
    await expect(detail.getByLabel('Réflexion : Recherches et corrélation')).toHaveValue('high');
    await expect(detail.getByLabel('Conservation des transcriptions')).toHaveValue('30');
    await expect(detail.getByLabel('Corrélation', { exact: true })).toHaveValue('off');
    await expect(detail.getByRole('checkbox', { name: 'ms-pricing' })).not.toBeChecked();
    await open(page, '/meetings/daily-orion');
    await expect(page.getByRole('region', { name: 'Détail de la réunion' }).getByText('Confidentielle', { exact: true })).toBeVisible();
  });

  test('base context typed then left with a shortcut is kept', async ({ page }) => {
    await open(page, '/projects/1?tab=context');
    const detail = page.getByRole('region', { name: 'Détail du projet' });
    const field = detail.getByLabel('Contexte de base', { exact: true });
    await field.fill('Bascule Atlas le 12 mars, pas un vendredi.');
    // Still in the field: the shortcut leaves the page without a blur first.
    await field.press('ControlOrMeta+1');
    await expect(page).toHaveURL(/#\/meetings$/);
    await open(page, '/projects/1?tab=context');
    await expect(detail.getByLabel('Contexte de base', { exact: true })).toHaveValue('Bascule Atlas le 12 mars, pas un vendredi.');
  });
});

test.describe('modèles de projet', () => {
  test('état du projet rédigé par l’agent et contexte de base proposé', async ({ page }) => {
    await open(page, '/projects/1?tab=status');
    const detail = page.getByRole('region', { name: 'Détail du projet' });
    await expect(detail.getByText('Pas encore d’état du projet.')).toBeVisible();
    await detail.getByRole('button', { name: 'Rédiger l’état du projet' }).click();
    await expect(detail.getByRole('article', { name: 'État du projet' })).toContainText('Où en est le projet');
    const proposal = detail.getByRole('region', { name: 'Mise à jour du contexte de base proposée' });
    await expect(proposal).toContainText('Mise en production prévue mardi.');
    // Rien ne change sans nous : le contexte de base reste tel quel tant qu'on n'accepte pas.
    await detail.getByRole('tab', { name: 'Contexte' }).click();
    await expect(detail.getByLabel('Contexte de base', { exact: true })).not.toHaveValue(/mardi/);
    await proposal.getByRole('button', { name: 'Remplacer le contexte' }).click();
    await expect(proposal).toHaveCount(0);
    await expect(detail.getByLabel('Contexte de base', { exact: true })).toHaveValue(/Mise en production prévue mardi\./);
    await detail.getByRole('tab', { name: 'État' }).click();
    await expect(detail.getByRole('button', { name: 'Mettre à jour' })).toBeVisible();
  });

  test('question à l’IA sur les réunions d’un projet', async ({ page }) => {
    await open(page, '/projects/1?tab=status');
    const detail = page.getByRole('region', { name: 'Détail du projet' });
    await detail.getByLabel('Question sur ce projet').fill('Qu’a-t-on décidé pour la pagination ?');
    await detail.getByRole('button', { name: 'Demander à l’IA' }).click();
    const answer = detail.getByRole('region', { name: 'Réponse sur le projet' });
    await expect(answer).toContainText('Qu’a-t-on décidé pour la pagination ?');
    await answer.getByRole('button', { name: 'Fermer la réponse' }).click();
    await expect(answer).toHaveCount(0);
  });

  test('brief avant la prochaine réunion du projet', async ({ page }) => {
    // The demo "Daily ORION" is seeded at 09:30 today: in the afternoon it is the last meeting
    // of the project, whatever the hour the suite runs at (#440).
    await page.clock.install({ time: new Date('2026-11-26T15:00:00+01:00') });
    await open(page, '/projects/1?tab=status');
    const brief = page.getByRole('region', { name: 'Brief avant la réunion' });
    await expect(brief.getByRole('link', { name: 'Daily ORION' })).toBeVisible();
    // Échéances de démonstration à venir : rien en retard.
    await expect(brief.getByRole('heading', { name: /Actions ouvertes/ })).not.toContainText('en retard');
    await expect(brief.getByRole('listitem').filter({ hasText: 'Ajouter la reprise sur erreur dans ms-booking' })).toContainText('Moi');
    await expect(brief.getByRole('listitem').filter({ hasText: 'Vérifier le quota' })).toBeVisible();
    await expect(brief).toContainText('pagination par 500');
    await expect(brief).not.toContainText('pagination par 1 000');
    await expect(brief).toContainText('Le délai d’attente de 2 s'.replace('’', "'"));
  });

  test('rattacher la série du calendrier d’une réunion à son projet', async ({ page }) => {
    await open(page, '/meetings/daily-orion');
    const head = page.getByRole('region', { name: 'Détail de la réunion' });
    await head.getByRole('button', { name: 'Rattacher toute la série' }).click();
    await expect(page.getByText('Série rattachée : les prochaines réunions rejoindront le projet.')).toBeVisible();
    await expect(head.getByText('Série rattachée', { exact: true })).toBeVisible();
    await open(page, '/projects/1?tab=settings');
    const detail = page.getByRole('region', { name: 'Détail du projet' });
    await detail.getByRole('button', { name: 'Détacher la série « Daily ORION » du projet' }).click();
    await expect(detail.getByText(/^Aucune\. Depuis une réunion issue/)).toBeVisible();
    await open(page, '/meetings/daily-orion');
    await expect(head.getByRole('button', { name: 'Rattacher toute la série' })).toBeVisible();
  });

  test('préparer le contexte de base d’un nouveau projet avec quelques questions', async ({ page }) => {
    await open(page, '/projects');
    await page.getByRole('button', { name: 'Nouveau projet' }).first().click();
    await page.getByRole('dialog').getByLabel('Nom du projet').fill('Atlas');
    await page.getByRole('dialog').getByRole('button', { name: 'Créer' }).click();
    const detail = page.getByRole('region', { name: 'Détail du projet' });
    const guide = detail.getByRole('region', { name: 'Questions pour démarrer' });
    await expect(guide.getByRole('button', { name: 'Ajouter au contexte' })).toBeDisabled();
    await guide.getByLabel('Objectif', { exact: true }).fill('Migrer la paie vers Atlas.');
    await guide.getByLabel('Échéances', { exact: true }).fill('Bascule le 12 mars.');
    await guide.getByRole('button', { name: 'Ajouter au contexte' }).click();
    await expect(guide).toHaveCount(0);
    await expect(detail.getByLabel('Contexte de base', { exact: true })).toHaveValue('Objectif : Migrer la paie vers Atlas.\nÉchéances : Bascule le 12 mars.');
    // Plus tard : les questions complètent le contexte existant.
    await detail.getByRole('button', { name: 'Compléter avec les questions' }).click();
    await guide.getByLabel('Points d’attention', { exact: true }).fill('Pas de bascule un vendredi.');
    await guide.getByRole('button', { name: 'Ajouter au contexte' }).click();
    await expect(detail.getByLabel('Contexte de base', { exact: true })).toHaveValue(/12 mars\.\n\nPoints d’attention : Pas de bascule un vendredi\.$/);
  });

  test('décision remplacée par une réunion plus récente, ou toujours valable', async ({ page }) => {
    await open(page, '/projects/1?tab=decisions');
    const detail = page.getByRole('region', { name: 'Détail du projet' });
    const old = detail.getByRole('listitem').filter({ hasText: 'pagination par 1 000' });
    await expect(old).toContainText('Remplacée par : Le batch de stations (APP-1251) passe en pagination par 500');
    await expect(detail.getByRole('listitem').last()).toContainText('pagination par 1 000');
    await old.getByRole('button', { name: '« Le batch de stations passe en pagination par 1 000. » est toujours valable' }).click();
    await expect(old).not.toContainText('Remplacée par');
    await expect(old).not.toHaveClass(/replaced/);
  });

  test('faire vérifier les actions par l’agent, puis confirmer ou écarter', async ({ page }) => {
    await open(page, '/projects/1?tab=actions');
    const detail = page.getByRole('region', { name: 'Détail du projet' });
    await detail.getByRole('button', { name: 'Vérifier avec l’agent' }).click();
    const checks = detail.getByRole('group', { name: 'Vérification de l’agent' });
    await expect(checks).toHaveCount(2);
    const done = checks.filter({ hasText: 'Semble faite' });
    await expect(done).toContainText('src/export.rs:12');
    // Sténo ne ferme rien seul : l'action reste à faire tant qu'on ne confirme pas.
    await expect(detail.getByLabel('Fait : Ajouter la reprise sur erreur dans ms-booking')).not.toBeChecked();
    await done.getByRole('button', { name: 'Marquer faite' }).click();
    await expect(detail.getByLabel('Fait : Ajouter la reprise sur erreur dans ms-booking')).toHaveCount(0);
    const other = checks.filter({ hasText: 'En cours' });
    await expect(other.getByRole('button', { name: 'Marquer faite' })).toHaveCount(0);
    await other.getByRole('button', { name: /Écarter la vérification/ }).click();
    await expect(checks).toHaveCount(0);
    await expect(detail.getByLabel('Fait : Vérifier le quota de l\'API des stations avec l\'équipe plateforme')).toBeVisible();
  });

  test('recherche limitée à un projet', async ({ page }) => {
    await open(page, '/search');
    // « reprise » : dans la daily ORION et dans la revue Brindille.
    await page.getByLabel('Rechercher dans toutes les réunions').fill('reprise');
    const results = main(page);
    await expect(results.getByRole('link', { name: /Daily ORION/ }).first()).toBeVisible();
    await expect(results.getByRole('link', { name: /Revue d'architecture — export Brindille/ }).first()).toBeVisible();
    await page.getByLabel('Projet', { exact: true }).selectOption({ label: 'Brindille' });
    await expect(results.getByRole('link', { name: /Revue d'architecture — export Brindille/ }).first()).toBeVisible();
    await expect(results.getByRole('link', { name: /Daily ORION/ })).toHaveCount(0);
    await expect(page).toHaveURL(/project=2/);
  });

  test('fusionner un projet dans un autre', async ({ page }) => {
    await open(page, '/projects/2');
    const detail = page.getByRole('region', { name: 'Détail du projet' });
    await detail.getByRole('button', { name: 'Actions du projet' }).click();
    await page.getByRole('menuitem', { name: 'Fusionner dans un autre projet…' }).click();
    await detail.getByLabel('Projet dans lequel fusionner').selectOption({ label: 'ORION' });
    await detail.getByRole('button', { name: 'Fusionner', exact: true }).click();
    await page.getByRole('dialog').getByRole('button', { name: 'Fusionner', exact: true }).click();
    await expect(page).toHaveURL(/#\/projects\/1/);
    await expect(detail.getByRole('heading', { name: 'ORION', exact: true })).toBeVisible();
    await expect(detail.getByRole('link', { name: /Revue d'architecture — export Brindille/ })).toBeVisible();
    await expect(page.getByRole('region', { name: 'Liste des projets' }).getByRole('link', { name: /Brindille/ })).toHaveCount(0);
  });

  test('exporter tout un projet en Markdown', async ({ page }) => {
    await open(page, '/projects/1');
    const detail = page.getByRole('region', { name: 'Détail du projet' });
    await detail.getByRole('button', { name: 'Actions du projet' }).click();
    const [download] = await Promise.all([page.waitForEvent('download'), page.getByRole('menuitem', { name: 'Exporter en Markdown' }).click()]);
    expect(download.suggestedFilename()).toBe('orion.md');
    const md = await (await download.createReadStream()).toArray().then((c) => Buffer.concat(c).toString('utf8'));
    expect(md).toMatch(/^# ORION\n/);
    expect(md).toContain('## Actions en attente');
    expect(md).toContain('- **Moi** — Ajouter la reprise sur erreur dans ms-booking');
    expect(md).toMatch(/### Daily ORION — \d{4}-\d{2}-\d{2}/);
    expect(md).not.toContain('pagination par 1 000');
  });

  test('menu actions of a project, with the keyboard', async ({ page }) => {
    await open(page, '/projects/1');
    const detail = page.getByRole('region', { name: 'Détail du projet' });
    const trigger = detail.getByRole('button', { name: 'Actions du projet' });
    await trigger.focus();
    await page.keyboard.press('Enter');
    const items = page.getByRole('menuitem');
    await expect(items.first()).toBeFocused();
    await page.keyboard.press('ArrowDown');
    await expect(items.nth(1)).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(page.getByRole('menu')).toBeHidden();
    await expect(trigger).toBeFocused();
    await page.keyboard.press('ArrowDown');
    await expect(items.first()).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(page.getByRole('menu')).toBeHidden();
  });

  test('exporter un projet comme modèle, puis l’importer', async ({ page }) => {
    await open(page, '/projects/2');
    const detail = page.getByRole('region', { name: 'Détail du projet' });
    await detail.getByRole('button', { name: 'Actions du projet' }).click();
    const [download] = await Promise.all([page.waitForEvent('download'), page.getByRole('menuitem', { name: 'Exporter comme modèle' }).click()]);
    expect(download.suggestedFilename()).toBe('brindille.toml');
    const toml = await (await download.createReadStream()).toArray().then((c) => Buffer.concat(c).toString('utf8'));
    expect(toml).toContain('name = "Brindille"');
    expect(toml).toContain('template = "client"');

    await page.locator('input[type=file][accept=".toml,text/plain"]').setInputFiles({ name: 'brindille.toml', mimeType: 'application/toml', buffer: Buffer.from(toml.replace('Brindille', 'Brindille 2027')) });
    await expect(page).toHaveURL(/#\/projects\/3\?tab=context/);
    await expect(detail.getByRole('heading', { name: 'Brindille 2027', exact: true })).toBeVisible();
    await expect(detail.getByText('Format : Point client')).toBeVisible();
  });
});

test.describe('IA locale (comptes rendus seulement)', () => {
  test('catalogue, téléchargement, puis questions grisées avec une explication', async ({ page }) => {
    await open(page, '/settings?section=agent');
    // Catalogue: size, memory and what this machine can run; nothing downloaded beforehand.
    const local = page.locator('[data-section="local-models"]');
    await expect(local.locator('[data-model]')).toHaveCount(4);
    // Supported for the summaries in 1.0 (D-007): no « Expérimental » label or note.
    await expect(page.locator('#local-ai [data-experimental]')).toHaveCount(0);
    await expect(local.locator('[data-experimental-note]')).toHaveCount(0);
    await expect(local.locator('[data-family]')).toHaveText(['Famille A', 'Famille B']);
    const balanced = local.locator('[data-model="moyen-8b"]');
    await expect(balanced).toContainText('5,2 Go à télécharger');
    await expect(balanced).toContainText('Qualité mesurée : 80/100');
    await expect(local.locator('[data-model="grand-14b"]')).toContainText('Trop gros pour cet ordinateur');
    await balanced.getByRole('button', { name: 'Télécharger (5,2 Go)' }).click();
    await expect(balanced.getByText('Téléchargé', { exact: true })).toBeVisible();
    await expect(balanced.getByRole('button', { name: 'Supprimer Modèle équilibré 8B' })).toBeVisible();

    // The local AI as the default agent: an explicit notice, and never offered for searches.
    await page.getByText(/^Autres agents/).click();
    await page.locator('label[data-agent="local"]').click();
    await expect(page.locator('[data-local-only]')).toBeVisible();
    const search = page.getByRole('group', { name: 'Recherches et corrélation' });
    await search.getByRole('button', { name: /^Agent : / }).click();
    await expect(page.getByRole('listbox', { name: 'Agent' }).getByRole('option', { name: 'IA locale (comptes rendus)', exact: true })).toHaveCount(0);
    await page.keyboard.press('Escape');
    await page.getByRole('button', { name: 'Enregistrer' }).click();
    await expect(page.getByText('Réglages enregistrés.')).toBeVisible();

    // Correlation: greyed out, the reason on hover and on keyboard focus (read by screen readers).
    await page.goto('/#/meetings/daily-orion');
    const correlate = page.getByRole('button', { name: 'Corréler' });
    await expect(correlate).toBeDisabled();
    const gate = page.locator('[data-unavailable="local-ai"]').filter({ has: correlate });
    const tip = gate.getByRole('tooltip');
    await expect(tip).toBeHidden();
    await gate.hover();
    await expect(tip).toBeVisible();
    await expect(tip).toContainText('Indisponible avec l’IA locale');
    await expect(gate).toHaveAttribute('aria-describedby', (await tip.getAttribute('id'))!);
    await page.mouse.move(0, 0);
    await gate.focus();
    await expect(tip).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(tip).toBeHidden();
    // Regenerating the summary stays available: the local AI writes it.
    await expect(page.getByRole('button', { name: 'Régénérer' })).toBeEnabled();

    // The question box of the live screen.
    await page.goto('/#/live');
    await main(page).getByRole('button', { name: 'Démarrer l’écoute' }).click();
    await expect(page.locator('#live-ask')).toBeDisabled();
    await main(page).getByRole('button', { name: 'Arrêter l’écoute' }).click();
  });

  test('réunion confidentielle : compte rendu par l’IA locale seulement (D-001)', async ({ page }) => {
    // Without a local model: no summary for a confidential meeting.
    await open(page, '/meetings/daily-orion');
    const detail = page.getByRole('region', { name: 'Détail de la réunion' });
    await detail.getByRole('button', { name: 'Réunion confidentielle' }).click();
    const dialog = page.getByRole('dialog');
    await expect(dialog).toContainText('ni compte rendu, ni corrélation, ni demande');
    await dialog.getByRole('button', { name: 'Marquer confidentielle' }).click();
    await expect(page.getByRole('button', { name: 'Régénérer' })).toBeDisabled();
    await detail.getByRole('button', { name: 'Réunion confidentielle' }).click();

    // A downloaded model: the setting is on by default, and the local AI writes the summary.
    await page.goto('/#/settings?section=privacy');
    await expect(page.getByRole('switch', { name: 'Compte rendu local pour les réunions confidentielles' })).toBeChecked();
    await page.goto('/#/settings?section=agent');
    const balanced = page.locator('[data-model="moyen-8b"]');
    await balanced.getByRole('button', { name: 'Télécharger (5,2 Go)' }).click();
    await expect(balanced.getByText('Téléchargé', { exact: true })).toBeVisible();
    await page.goto('/#/meetings/daily-orion');
    await detail.getByRole('button', { name: 'Réunion confidentielle' }).click();
    // Its summary was written by the cloud agent before: said so; a new version is the local AI's.
    await expect(dialog).toContainText('déjà rédigé par votre agent IA, reste consultable');
    await dialog.getByRole('button', { name: 'Marquer confidentielle' }).click();
    await expect(page.getByRole('button', { name: 'Corréler' })).toBeDisabled();
    await page.getByRole('button', { name: 'Régénérer' }).click();
    await expect(detail.getByText(/Généré par IA locale/)).toBeVisible({ timeout: 8000 });
  });

  test('participant notice copied from Settings → Privacy (#1009)', async ({ page, context }) => {
    await context.grantPermissions(['clipboard-read', 'clipboard-write']);
    await page.goto('/#/settings?section=privacy');
    await page.getByRole('button', { name: 'Copier l’avis en anglais' }).click();
    await expect(page.getByText('Avis copié : collez-le dans l’invitation à la réunion.')).toBeVisible();
    const copied = await page.evaluate(() => navigator.clipboard.readText());
    expect(copied).toContain('Notice: this meeting is transcribed');
    expect(copied).toContain('the audio never leaves it');
  });

  test('panneau de barre de menu : demande rapide grisée', async ({ page }) => {
    await page.goto('/#/settings?section=agent');
    await page.getByText(/^Autres agents/).click();
    await page.locator('label[data-agent="local"]').click();
    await page.getByRole('button', { name: 'Enregistrer' }).click();
    await expect(page.getByText('Réglages enregistrés.')).toBeVisible();
    await page.setViewportSize({ width: 360, height: 520 });
    await page.goto('/#/tray');
    await expect(page.getByLabel('Demande rapide')).toBeDisabled();
    await expect(page.getByRole('button', { name: 'Démarrer l’écoute' })).toBeEnabled();
  });
});

test.describe('quota de l’agent épuisé', () => {
  type Mock = { __stenoMock: { quota(id: string, minutes?: number, agent?: string): void } };

  test('le compte rendu attend le quota ; « Réessayer maintenant » le relance', async ({ page }) => {
    await open(page, '/settings?section=reports');
    await page.getByLabel('Délai avant la rédaction').selectOption({ label: '1 minute' });
    await page.getByRole('button', { name: 'Enregistrer' }).click();
    await expect(page.getByText('Réglages enregistrés.')).toBeVisible();
    await nav(page).getByRole('link', { name: 'En direct', exact: true }).click();
    await main(page).getByRole('button', { name: 'Démarrer l’écoute' }).click();
    const live = main(page);
    await live.getByRole('button', { name: 'Arrêter l’écoute' }).click();
    // Automatic writing: the window announces the countdown, "Plus tard" leaves it running.
    await expect(stopWindow(page)).toHaveAccessibleDescription(/rédigé automatiquement/);
    await stopWindow(page).getByRole('button', { name: 'Plus tard' }).click();
    await expect(page.getByRole('heading', { name: /Rédaction du compte rendu dans/ })).toBeVisible();
    const id = decodeURIComponent(new URL(page.url()).hash.split('/meetings/')[1].split('?')[0]);
    await page.evaluate((id) => (window as unknown as Mock).__stenoMock.quota(id, 30), id);
    await expect(page.getByRole('heading', { name: 'Compte rendu en attente de quota', exact: true })).toBeVisible();
    await expect(main(page).getByText(/Quota de Claude Code épuisé : nouvel essai automatique (à|le) /)).toBeVisible();
    await expect(page.getByRole('button', { name: 'Rédiger maintenant' })).toHaveCount(0);
    await page.getByRole('button', { name: 'Réessayer maintenant' }).click();
    await expect(page.locator('article.report')).toBeVisible({ timeout: 8000 });
  });

  test('une nouvelle version en attente du quota garde l’ancienne lisible', async ({ page }) => {
    await open(page, '/meetings/daily-orion');
    const detail = page.getByRole('region', { name: 'Détail de la réunion' });
    await expect(detail.getByRole('region', { name: 'En bref' })).toContainText('APP-1251 bloqué');
    await page.evaluate(() => (window as unknown as Mock).__stenoMock.quota('daily-orion', 90, 'Codex'));
    const waiting = detail.getByRole('status').filter({ hasText: 'Quota de Codex épuisé' });
    await expect(waiting).toContainText(/Nouvelle version en attente\. Quota de Codex épuisé : nouvel essai automatique (à|le) /);
    await expect(detail.getByRole('region', { name: 'En bref' })).toContainText('APP-1251 bloqué');
    await waiting.getByRole('button', { name: 'Réessayer maintenant' }).click();
    await expect(waiting).toHaveCount(0);
    await expect(detail.getByLabel('Version du compte rendu')).toBeVisible({ timeout: 8000 });
  });

  test('un autre agent seulement au choix de l’utilisateur ; agent de secours dans les réglages', async ({ page }) => {
    await open(page, '/meetings/daily-orion');
    const detail = page.getByRole('region', { name: 'Détail de la réunion' });
    await expect(detail.getByRole('region', { name: 'En bref' })).toBeVisible();
    await page.evaluate(() => (window as unknown as Mock).__stenoMock.quota('daily-orion', 90, 'Claude Code'));
    const waiting = detail.getByRole('status').filter({ hasText: 'Quota de Claude Code épuisé' });
    const useCodex = waiting.getByRole('button', { name: 'Utiliser Codex pour ce compte rendu', exact: true });
    await expect(useCodex).toBeVisible();
    // Neither the agent out of quota nor one that is not installed is offered.
    await expect(waiting.getByRole('button', { name: /Utiliser Claude Code|Utiliser Gemini CLI|Utiliser Commande/ })).toHaveCount(0);
    await useCodex.click();
    await expect(page.getByText('Codex rédige le compte rendu.')).toBeVisible();
    await expect(waiting).toHaveCount(0);
    await expect(detail.getByLabel('Version du compte rendu')).toBeVisible({ timeout: 8000 });

    await open(page, '/settings?section=agent');
    const backup = page.getByLabel('Agent de secours si le quota est épuisé');
    await expect(backup).toHaveValue('');
    await expect(backup.locator('option', { hasText: 'Gemini CLI' })).toHaveCount(0);
    await backup.selectOption({ label: 'Codex' });
    await page.getByRole('button', { name: 'Enregistrer' }).click();
    await expect(page.getByText('Réglages enregistrés.')).toBeVisible();
    await page.reload();
    await expect(page.getByLabel('Agent de secours si le quota est épuisé')).toHaveValue('codex');
  });
});
