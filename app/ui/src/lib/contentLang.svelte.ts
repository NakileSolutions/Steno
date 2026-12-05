// Language of a meeting's content, for the `lang` attribute of the transcript and the report
// (WCAG 3.1.2 Language of Parts): screen readers and braille displays then read an English or
// German meeting with the right voice and table. `undefined` leaves the attribute out, so the
// document's language (the interface's) applies.
import { prefs } from './prefs.svelte';
import { projects } from './projects.svelte';

/** An ISO 639-1 code, as the core stores them; `auto`, `off` and anything else are not. */
const code = (language: string | null | undefined): string | undefined =>
  language && /^[a-z]{2}$/.test(language) ? language : undefined;

/**
 * Spoken language of a meeting, as the core picks it for transcription: the project's, else
 * a forced end-of-meeting retranscription language. `auto` (the interface language) and
 * `off` (the live transcription, in the interface language) give `undefined`.
 */
export function spokenLanguage(projectLanguage: string | null | undefined, finalTranscription: string | null | undefined): string | undefined {
  return code(projectLanguage) ?? code(finalTranscription);
}

/** Language of a meeting's report: the project's; otherwise the core writes it in the interface language. */
export function reportLanguage(projectLanguage: string | null | undefined): string | undefined {
  return code(projectLanguage);
}

const projectLanguage = (projectId: number | null | undefined) =>
  projectId ? projects.list.find((p) => p.id === projectId)?.language : null;

/** `lang` of the sentences of a meeting in this project (`undefined`: left out). */
export const transcriptLang = (projectId: number | null | undefined) => spokenLanguage(projectLanguage(projectId), prefs.finalTranscription);

/** `lang` of the report of a meeting in this project. */
export const reportLang = (projectId: number | null | undefined) => reportLanguage(projectLanguage(projectId));
