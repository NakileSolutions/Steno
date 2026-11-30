// Projets contre le cœur réel : création dans l'interface, contexte de base et format,
// rattachement d'une réunion, filtres, archivage. Tout est supprimé à la fin : le serveur est
// partagé avec le scénario complet.
import { expect, test } from '@playwright/test';
import { go, main } from './helpers';

test('projets : création, contexte de base, rattachement et filtres', async ({ page }) => {
  const invoke = async (cmd: string, data: Record<string, unknown> = {}) => {
    const r = await page.request.post(`/api/invoke/${cmd}`, { data });
    expect(r.ok(), `${cmd} : ${await r.text()}`).toBe(true);
    return r.json();
  };
  await invoke('complete_onboarding');
  const planned = await invoke('plan_meeting', { title: 'Comité Atlas', scheduledAt: new Date(Date.now() + 86_400_000).toISOString() });
  let projectId: number | null = null;
  try {
    await go(page, '/projects');
    await page.getByRole('button', { name: 'Nouveau projet' }).first().click();
    await page.getByRole('dialog').getByLabel('Nom du projet').fill('  Migration   Atlas ');
    await page.getByRole('dialog').getByRole('button', { name: 'Créer' }).click();
    await expect(page).toHaveURL(/#\/projects\/\d+\?tab=context/);
    projectId = Number(/projects\/(\d+)/.exec(page.url())![1]);
    const detail = page.getByRole('region', { name: 'Détail du projet' });
    await expect(detail.getByRole('heading', { name: 'Migration Atlas', exact: true })).toBeVisible();

    // Questions pour démarrer : les réponses composent le contexte de base, enregistré par le cœur.
    const guide = detail.getByRole('region', { name: 'Questions pour démarrer' });
    await guide.getByLabel('Objectif', { exact: true }).fill('Migrer la paie.');
    await guide.getByRole('button', { name: 'Ajouter au contexte' }).click();
    await expect.poll(async () => (await invoke('get_project', { id: projectId })).context).toBe('Objectif : Migrer la paie.');
    await detail.getByLabel('Contexte de base', { exact: true }).fill('Bascule prévue le 12 mars.');
    await detail.getByLabel('Format du compte rendu').selectOption('client');
    await expect(detail.getByText('Format : Point client')).toBeVisible();
    await detail.getByLabel('Langue des réunions').selectOption('en');
    await expect(detail.getByText('Langue : Anglais')).toBeVisible();
    const p = await invoke('get_project', { id: projectId });
    expect([p.name, p.context, p.template, p.language]).toEqual(['Migration Atlas', 'Bascule prévue le 12 mars.', 'client', 'en']);
    const bad = await page.request.post('/api/invoke/update_project', { data: { id: projectId, name: 'X', language: 'xx' } });
    expect(bad.ok()).toBe(false);

    // Rattachement depuis la page de la réunion : son format devient celui du projet.
    await go(page, `/meetings/${planned.id}`);
    await page.getByLabel('Projet de la réunion', { exact: true }).selectOption({ label: 'Migration Atlas' });
    await expect.poll(async () => (await invoke('get_meeting', { id: planned.id })).meeting.project_id).toBe(projectId);
    const ctx = await invoke('get_meeting_context', { id: planned.id });
    expect([ctx.inherited_template, ctx.inherited_source]).toEqual(['client', 'project']);

    // Question sur les réunions du projet : la demande garde son projet, l'agent répond.
    const asked = await invoke('ask_history', { query: 'Qu’a-t-on décidé pour la bascule ?', projectId });
    expect(asked.project_id).toBe(projectId);
    await expect.poll(async () => (await invoke('recent_requests', { limit: 20 })).find((r: { id: string }) => r.id === asked.id)?.status, { timeout: 30_000 }).toBe('done');

    // Brief : rien à préparer encore (aucune réunion passée, aucune action) ; affiché dans la préparation.
    const brief = await invoke('project_brief', { id: projectId, meetingId: planned.id });
    expect([brief.last_meeting, brief.decisions, brief.questions, brief.actions]).toEqual([null, [], '', []]);
    await expect(page.getByRole('region', { name: 'Brief avant la réunion' })).toContainText('Rien à préparer');

    // Série du calendrier : pas d'événement récurrent derrière cette réunion, rien à rattacher.
    const noSeries = await page.request.post('/api/invoke/link_calendar_series', { data: { meetingId: planned.id, link: true } });
    expect(noSeries.ok()).toBe(false);
    expect((await invoke('get_meeting_context', { id: planned.id })).series ?? null).toBeNull();
    const unknownSeries = await page.request.post('/api/invoke/unlink_calendar_series', { data: { series: 'inconnue' } });
    expect(unknownSeries.ok()).toBe(false);

    // Filtres : réunions du projet, sans projet.
    expect((await invoke('list_meetings', { filter: { projectId } })).map((m: { id: string }) => m.id)).toEqual([planned.id]);
    const without = await invoke('list_meetings', { filter: { noProject: true } });
    expect(without.some((m: { id: string }) => m.id === planned.id)).toBe(false);

    await go(page, `/projects/${projectId}`);
    await expect(main(page).getByRole('link', { name: /Comité Atlas/ })).toBeVisible();

    // Suggestion au démarrage : même titre (dates mises à part) qu'une réunion du projet.
    expect(await invoke('suggest_project', { title: 'Comité Atlas 05/04 | Microsoft Teams' })).toBe(projectId);
    expect(await invoke('suggest_project', { title: 'Autre sujet' })).toBeNull();
    expect(await invoke('suggest_project', { meetingId: planned.id })).toBeNull();

    // Réglages du projet : ne gardent que ce qui existe ; la confidentialité gagne la réunion.
    // Connecteurs de l'agent relevés : un nom qui n'en est pas est écarté.
    await invoke('refresh_connectors');
    const set = await invoke('set_project_settings', {
      id: projectId,
      settings: { repoIds: [999], connectors: ['inconnu'], correlation: 'off', confidential: true, retentionDays: 7 },
    });
    expect([set.repo_ids, set.connectors, set.correlation, set.confidential, set.retention_days]).toEqual([[], [], 'off', true, 7]);
    expect((await invoke('get_meeting', { id: planned.id })).meeting.confidential).toBe(true);
    const unconf = await page.request.post('/api/invoke/set_confidential', { data: { id: planned.id, on: false } });
    expect(unconf.ok()).toBe(false);
    const blank = { agent: '', model: '', effort: '' };
    const withAgent = await invoke('set_project_settings', {
      id: projectId,
      settings: { repoIds: null, connectors: null, correlation: null, confidential: false, retentionDays: null,
        agent: { search: { agent: 'codex', model: 'gpt-5.5', effort: 'high' }, summary: blank, quick: blank } },
    });
    expect(withAgent.agent.search).toEqual({ agent: 'codex', model: 'gpt-5.5', effort: 'high' });
    const badAgent = await page.request.post('/api/invoke/set_project_settings', {
      data: { id: projectId, settings: { repoIds: null, connectors: null, correlation: null, confidential: false, retentionDays: null,
        agent: { search: { agent: 'inconnu', model: '', effort: '' }, summary: blank, quick: blank } } },
    });
    expect(badAgent.ok()).toBe(false);
    expect(await badAgent.text()).toContain('inconnu');
    const partial = await page.request.post('/api/invoke/set_project_settings', { data: { id: projectId, settings: { confidential: false } } });
    expect(partial.ok()).toBe(false);
    await invoke('set_project_settings', { id: projectId, settings: { repoIds: null, connectors: null, correlation: null, confidential: false, retentionDays: null } });

    // Export de tout le projet en Markdown.
    const md: string = await invoke('export_project_markdown', { id: projectId });
    expect(md).toMatch(/^# Migration Atlas\n/);
    expect(md).toContain('## Contexte de base\n\nBascule prévue le 12 mars.');

    // Modèle de projet : exporté sans dépôts ni connecteurs, réimporté en un nouveau projet.
    const toml: string = await invoke('export_project', { id: projectId });
    expect(toml).toContain('name = "Migration Atlas"');
    expect(toml).not.toContain('repo_ids');
    const copy = await invoke('import_project', { toml: toml.replace('name = "Migration Atlas"', 'name = "Atlas bis"') });
    expect([copy.name, copy.template, copy.language]).toEqual(['Atlas bis', 'client', 'en']);
    // Fusion : la copie rejoint le projet, qui garde son nom ; elle disparaît.
    const merged = await invoke('merge_projects', { from: copy.id, into: projectId });
    expect(merged.name).toBe('Migration Atlas');
    expect((await invoke('list_projects', { includeArchived: true })).some((x: { id: number }) => x.id === copy.id)).toBe(false);
    const self = await page.request.post('/api/invoke/merge_projects', { data: { from: projectId, into: projectId } });
    expect(self.ok()).toBe(false);
    const badToml = await page.request.post('/api/invoke/import_project', { data: { toml: 'pas = = du toml' } });
    expect(badToml.ok()).toBe(false);
    // Décision remplacée : rien à rétablir pour une décision inconnue.
    const badRestore = await page.request.post('/api/invoke/restore_decision', { data: { id: 999_999 } });
    expect(badRestore.ok()).toBe(false);

    // Archivage : hors de la liste par défaut, et plus aucune nouvelle réunion.
    await invoke('set_project_archived', { id: projectId, on: true });
    expect((await invoke('list_projects')).some((x: { id: number }) => x.id === projectId)).toBe(false);
    expect((await invoke('list_projects', { includeArchived: true })).some((x: { id: number }) => x.id === projectId)).toBe(true);
    const refused = await page.request.post('/api/invoke/start_meeting', { data: { projectId } });
    expect(refused.ok()).toBe(false);

    // Suggestions : rien ici (une seule réunion, rattachée) ; rattachement en lot et refus.
    expect(await invoke('suggest_projects')).toEqual([]);
    await invoke('dismiss_project_suggestion', { key: 'Comité Atlas 12/03' });
    expect(await invoke('set_meetings_project', { meetingIds: [planned.id], projectId: null })).toBe(1);
  } finally {
    if (projectId) await invoke('delete_project', { id: projectId });
    await invoke('delete_meeting', { id: planned.id });
  }
  expect((await invoke('list_projects', { includeArchived: true })).length).toBe(0);
});
