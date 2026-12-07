<script lang="ts">
  // Confirmation window of a `.steno` file holding a new meeting: what the file holds, then where
  // it goes: a new meeting (project, confidential; the default, as before merging existed), or merged
  // into one of the user's meetings. For a merge, the meeting that took place at the same time (the
  // longest overlap) is preselected and named next to the choice; otherwise the user picks one from
  // the recent meetings, searched by title. Nothing is written before "Import" or "Merge".
  import { api } from '../api';
  import { navigate } from '../router.svelte';
  import { closeImport, mergedMessage, stenoFiles } from '../stenoFiles.svelte';
  import { loadProjects, pickable, projects } from '../projects.svelte';
  import { clockDuration, fullDate, time } from '../format';
  import { toast } from '../ui.svelte';
  import { t, tn } from '../i18n.svelte';
  import type { MergeCandidate } from '../types';

  /** A meeting the file may be merged into: one at the same time (`overlap`, seconds) or a recent one. */
  type Target = Pick<MergeCandidate, 'meeting_id' | 'title' | 'started_at' | 'ended_at' | 'confidential'> & { overlap?: number };

  /** Recent meetings listed for a search (those at the same time come first, always). */
  const MAX_LISTED = 8;

  let el: HTMLDialogElement | undefined = $state();
  let mode = $state<'new' | 'merge'>('new');
  let project = $state('');
  let confidential = $state(false);
  let target = $state('');
  let query = $state('');
  let recent = $state<Target[] | null>(null);
  let loading = $state(false);
  let busy = $state(false);
  let error = $state<string | null>(null);

  const file = $derived(stenoFiles.pending);
  const preview = $derived(file?.preview ?? null);
  const meeting = $derived(preview?.meetings[0] ?? null);
  const candidates = $derived<Target[]>((preview?.merge_candidates ?? []).map((c) => ({ ...c, overlap: c.overlap_seconds })));

  $effect(() => {
    if (file && el && !el.open) {
      // A meeting of the user's at the same time is most likely the same meeting: merging into it
      // is the default (the maintainer's choice); otherwise a new meeting.
      target = file.preview.merge_candidates?.[0]?.meeting_id ?? '';
      project = '';
      confidential = false;
      query = '';
      recent = null;
      error = null;
      mode = target ? 'merge' : 'new';
      if (mode === 'merge') void loadRecent();
      void loadProjects();
      el.showModal();
    } else if (!file && el?.open) el.close();
  });

  /** The user's recent meetings that may take a merge: neither planned nor being listened to. */
  async function loadRecent() {
    if (recent) return;
    recent = [];
    loading = true;
    try {
      const list = await api.listMeetings({ limit: 200 });
      recent = list.filter((m) => m.status !== 'live' && m.status !== 'planned').map((m) => ({
        meeting_id: m.id, title: m.title, started_at: m.started_at, ended_at: m.ended_at, confidential: m.confidential,
      }));
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      loading = false;
    }
  }

  function chooseMerge() {
    mode = 'merge';
    void loadRecent();
  }

  /** Lowercase, without accents: a title matches the search whatever its case and accents. */
  const fold = (s: string) => s.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase();

  const choices = $derived.by((): Target[] => {
    const q = fold(query.trim());
    const matches = (m: Target) => !q || fold(m.title ?? '').includes(q);
    const same = new Set(candidates.map((c) => c.meeting_id));
    const others = (recent ?? []).filter((m) => !same.has(m.meeting_id) && matches(m)).slice(0, MAX_LISTED);
    return [...candidates.filter(matches), ...others];
  });
  const chosen = $derived([...candidates, ...(recent ?? [])].find((m) => m.meeting_id === target) ?? null);

  async function submit() {
    if (!file || busy || (mode === 'merge' && !chosen)) return;
    busy = true;
    error = null;
    try {
      if (mode === 'merge' && chosen) {
        const out = file.password
          ? await api.mergeMeetingFile(file.data, chosen.meeting_id, file.password)
          : await api.mergeMeetingFile(file.data, chosen.meeting_id);
        closeImport();
        navigate(`/meetings/${out.meeting_id}`);
        toast(mergedMessage(out));
        return;
      }
      const out = await api.importMeetingFile(file.data, {
        projectId: project ? Number(project) : null,
        confidential,
        // The password the file was opened with, if it is protected.
        ...(file.password ? { password: file.password } : {}),
      });
      closeImport();
      navigate(`/meetings/${out.meeting_id}`);
      if (out.status === 'created') toast(t('Réunion importée.'));
    } catch (e) {
      // The core's message, already in the interface language.
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }
</script>

<dialog bind:this={el} oncancel={(e) => { e.preventDefault(); closeImport(); }} aria-labelledby="import-title">
  {#if file && preview && meeting}
    <form onsubmit={(e) => { e.preventDefault(); submit(); }}>
      <h2 id="import-title">{t('Importer une réunion')}</h2>
      <div class="card">
        <p class="mtitle">{meeting.title || t('Réunion sans titre')}</p>
        <p class="small muted tnum">{fullDate(meeting.started_at)} · {time(meeting.started_at)}{#if meeting.ended_at}{' – '}{time(meeting.ended_at)}{/if}</p>
        <p class="small sender">
          {#if preview.sender}{t('Envoyée par {sender}', { sender: preview.sender })}{:else}{t('Expéditeur non indiqué')}{/if}
        </p>
        {#if preview.sender}<p class="faint small">{t('Nom saisi par l’expéditeur, non vérifié.')}</p>{/if}
        <ul class="facts small">
          <li>{tn(meeting.segments, '{n} phrase', '{n} phrases')}</li>
          <li>{tn(meeting.decisions, '{n} décision', '{n} décisions')}</li>
          <li>{tn(meeting.actions, '{n} action', '{n} actions')}</li>
          <li>{tn(meeting.refs, '{n} lien', '{n} liens')}</li>
          <li>{preview.transcript ? t('Transcription incluse') : t('Sans transcription')}</li>
        </ul>
        <p class="faint small tnum">{t('Fichier écrit le {date} à {time}', { date: fullDate(preview.exported_at), time: time(preview.exported_at) })}</p>
      </div>
      <fieldset class="col">
        <legend class="small muted">{t('Où mettre la réunion')}</legend>
        <label class="check">
          <input type="radio" name="import-mode" value="new" checked={mode === 'new'} onchange={() => (mode = 'new')} />
          <span>{t('Nouvelle réunion')}</span>
        </label>
        <label class="check">
          <input type="radio" name="import-mode" value="merge" checked={mode === 'merge'} onchange={chooseMerge} />
          <span>{t('Fusionner avec une réunion existante')}{#if candidates.length}<span class="faint small">{' — '}{t('« {title} » a eu lieu en même temps', { title: candidates[0].title || t('Réunion sans titre') })}</span>{/if}</span>
        </label>
      </fieldset>
      {#if mode === 'new'}
        <label class="col">
          <span class="small muted">{t('Projet')}</span>
          <select class="input" bind:value={project} aria-label={t('Projet de la réunion importée')}>
            <option value="">{t('Sans projet')}</option>
            {#each pickable(projects.list) as p (p.id)}<option value={String(p.id)}>{p.name}</option>{/each}
          </select>
        </label>
        <label class="check">
          <input type="checkbox" bind:checked={confidential} />
          <span>{t('Confidentielle')}<span class="faint small">{' — '}{t('aucun appel à une IA qui quitte l’ordinateur')}</span></span>
        </label>
      {:else}
        <input class="input" type="search" bind:value={query} placeholder={t('Rechercher par titre…')} aria-label={t('Rechercher une réunion par son titre')} />
        <fieldset class="targets" aria-label={t('Réunion où fusionner')}>
          {#each choices as m (m.meeting_id)}
            <label class="target">
              <input type="radio" name="merge-target" value={m.meeting_id} bind:group={target} />
              <span class="grow">
                <span class="ttitle">{m.title || t('Réunion sans titre')}</span>
                <span class="faint small tnum">{fullDate(m.started_at)} · {time(m.started_at)}{#if m.ended_at}{' – '}{time(m.ended_at)}{/if}{#if m.overlap}{' · '}{t('{d} en même temps', { d: clockDuration(m.overlap, false) })}{/if}{#if m.confidential}{' · '}{t('Confidentielle')}{/if}</span>
              </span>
            </label>
          {:else}
            <p class="faint small">{loading ? t('Chargement…') : t('Aucune réunion trouvée.')}</p>
          {/each}
        </fieldset>
        <p class="faint small">
          {t('Les phrases présentes des deux côtés ne sont gardées qu’une fois ; les actions, décisions et liens nouveaux sont ajoutés. Rien de votre réunion n’est retiré. Avec la rédaction automatique, un nouveau compte rendu est rédigé ; sinon, régénérez-le quand vous voulez.')}
        </p>
        {#if chosen}
          <p class="small" role="status">
            {#if chosen.confidential}{t('Réunion confidentielle : elle le reste, et son compte rendu n’est rédigé que par l’IA locale.')}
            {:else}{t('Le titre, le projet et la confidentialité restent ceux de « {title} ».', { title: chosen.title || t('Réunion sans titre') })}{/if}
          </p>
        {/if}
      {/if}
      {#if error}<p class="err small" role="alert">{error}</p>{/if}
      <div class="row actions">
        <button type="button" class="btn" onclick={closeImport}>{t('Annuler')}</button>
        {#if mode === 'merge'}
          <button type="submit" class="btn primary" disabled={busy || !chosen}>{t('Fusionner')}</button>
        {:else}
          <button type="submit" class="btn primary" disabled={busy}>{t('Importer')}</button>
        {/if}
      </div>
    </form>
  {/if}
</dialog>

<style>
  dialog { width: min(480px, calc(100vw - 32px)); padding: 22px 22px 18px; border: 1px solid var(--line); border-radius: 16px; background: var(--surface); color: var(--text); box-shadow: var(--shadow); }
  dialog::backdrop { background: rgba(15, 17, 23, 0.38); }
  form { display: flex; flex-direction: column; gap: 12px; }
  h2 { font-size: var(--fs-h3); }
  .card { display: flex; flex-direction: column; gap: 3px; padding: 12px 14px; border: 1px solid var(--line); border-radius: 12px; background: var(--surface-2); }
  .mtitle { font-weight: 600; overflow-wrap: anywhere; }
  .sender { margin-top: 6px; overflow-wrap: anywhere; }
  .facts { display: flex; flex-wrap: wrap; gap: 4px 14px; margin: 6px 0 2px; padding: 0; list-style: none; color: var(--text-2); }
  fieldset { border: 0; margin: 0; padding: 0; }
  .col { display: flex; flex-direction: column; gap: 6px; }
  .check { display: flex; align-items: center; gap: 8px; cursor: pointer; }
  .targets { display: flex; flex-direction: column; gap: 2px; max-height: 220px; overflow-y: auto; }
  .target { display: flex; align-items: flex-start; gap: 8px; padding: 6px 8px; border-radius: 8px; cursor: pointer; }
  .target:hover { background: var(--surface-2); }
  .target input { margin-top: 3px; }
  .target .grow { display: flex; flex-direction: column; min-width: 0; }
  .ttitle { overflow-wrap: anywhere; }
  .err { color: var(--err); }
  .actions { justify-content: flex-end; gap: 8px; margin-top: 6px; }
</style>
