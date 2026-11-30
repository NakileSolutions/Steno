// Projets (archivés compris), partagés par les filtres, les sélecteurs et l'onglet Projets ;
// rafraîchis sur `steno://meetings` (le cœur l'émet aussi quand un projet change).
import { api, onEvent } from './api';
import type { ProjectSummary } from './types';

export const projects = $state<{ list: ProjectSummary[]; loaded: boolean }>({ list: [], loaded: false });

export async function loadProjects(): Promise<void> {
  try {
    projects.list = await api.listProjects(true);
  } catch {
    // Liste indisponible (backend arrêté) : les sélecteurs restent vides.
  } finally {
    projects.loaded = true;
  }
}

let started = false;
export function initProjects(): void {
  if (started) return;
  started = true;
  void loadProjects();
  onEvent('steno://meetings', () => void loadProjects());
}

/** Projets proposés dans un sélecteur : non archivés, plus celui déjà choisi s'il l'est. */
export function pickable(list: ProjectSummary[], current?: number | null): ProjectSummary[] {
  return list.filter((p) => !p.archived || p.id === current).sort((a, b) => a.name.localeCompare(b.name));
}

/** Projet suggéré pour une réunion qui va démarrer (titre de l'appel ou saisi), ou `null`. */
export async function suggestedProject(title?: string | null): Promise<number | null> {
  if (!title?.trim()) return null;
  try {
    return await api.suggestProject(title.trim());
  } catch {
    return null;
  }
}

export function projectName(list: ProjectSummary[], id?: number | null): string | null {
  return id ? (list.find((p) => p.id === id)?.name ?? null) : null;
}
