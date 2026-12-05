<script lang="ts" module>
  /** Meetings or projects checked in their list, to delete at once; `names`: by id, for the window. */
  export type BulkDeleteRequest =
    | { kind: 'meetings'; ids: string[]; names: Record<string, string> }
    | { kind: 'projects'; ids: number[]; names: Record<string, string> };
</script>

<script lang="ts">
  // One confirmation for several meetings or projects: the core's preview says how many will be
  // deleted and which ones are left out, and why, before anything is deleted; for projects, the
  // same choice as for one (keep their meetings, without a project, or delete them too). Only
  // what the preview listed is then deleted, each item checked again by the core.
  import { untrack } from 'svelte';
  import { api } from '../api';
  import type { BulkOutcome, BulkSkipped } from '../types';
  import { toast, toastError } from '../ui.svelte';
  import { t, tn } from '../i18n.svelte';

  let { request = $bindable(null), ondone }: { request?: BulkDeleteRequest | null; ondone?: (deleted: (string | number)[]) => void } = $props();

  let el: HTMLDialogElement | undefined = $state();
  let preview = $state<BulkOutcome<string | number> | null>(null);
  let error = $state('');
  let withMeetings = $state(false);
  let busy = $state(false);
  let seq = 0;

  const projects = $derived(request?.kind === 'projects');
  const n = $derived(preview?.deleted.length ?? 0);
  const m = $derived(preview?.meetings ?? 0);
  // Deleting the projects' meetings too: as for one project (where its name is typed), a second
  // safeguard in this same window, the number of meetings deleted, typed. Not when they are only
  // detached.
  let typed = $state('');
  const typeToConfirm = $derived(projects && withMeetings && n > 0 && m > 0 ? String(m) : null);
  const canConfirm = $derived(!typeToConfirm || typed.trim() === typeToConfirm);

  $effect(() => {
    const dialog = el;
    if (request && dialog && !dialog.open) {
      untrack(() => {
        withMeetings = false;
        busy = false;
        dialog.showModal();
        void load();
      });
    } else if (!request && dialog?.open) dialog.close();
  });

  async function load() {
    const r = request;
    if (!r) return;
    const my = ++seq;
    preview = null;
    error = '';
    typed = '';
    try {
      const p = r.kind === 'meetings' ? await api.previewDeleteMeetings(r.ids) : await api.previewDeleteProjects(r.ids, withMeetings);
      if (my === seq) preview = p;
    } catch (e) {
      if (my === seq) error = e instanceof Error ? e.message : String(e);
    }
  }

  /** Projects: keep their meetings (detached) or delete them too; what is left out may change. */
  function choose(on: boolean) {
    if (withMeetings === on) return;
    withMeetings = on;
    void load();
  }

  function close() {
    seq++;
    request = null;
    preview = null;
  }

  function name(s: BulkSkipped<string | number>): string {
    return s.title ?? request?.names[String(s.id)] ?? (request?.kind === 'meetings' ? t('Réunion sans titre') : String(s.id));
  }

  function reason(s: BulkSkipped<string | number>): string {
    switch (s.reason) {
      case 'live':
        return projects ? t('une de ses réunions est en cours d’écoute') : t('en cours d’écoute');
      case 'planned':
        return t('prévue, pas encore eu lieu');
      case 'not_found':
        return projects ? t('introuvable, peut-être déjà supprimé') : t('introuvable, peut-être déjà supprimée');
      default:
        return t('échec de la suppression');
    }
  }

  const title = $derived.by(() => {
    if (projects) return n ? tn(n, 'Supprimer {n} projet ?', 'Supprimer {n} projets ?') : t('Aucun projet à supprimer');
    return n ? tn(n, 'Supprimer {n} réunion ?', 'Supprimer {n} réunions ?') : t('Aucune réunion à supprimer');
  });

  const message = $derived.by(() => {
    if (!preview) return [];
    if (!n) return [projects ? t('Aucun des projets sélectionnés ne peut être supprimé.') : t('Aucune des réunions sélectionnées ne peut être supprimée.')];
    if (!projects) {
      return [tn(n, 'Sa transcription, son compte rendu, ses demandes et ses notes seront supprimés définitivement.', 'Leurs transcriptions, comptes rendus, demandes et notes seront supprimés définitivement.')];
    }
    const meetings = !m
      ? []
      : withMeetings
        ? [tn(m, 'Leur réunion (transcription, compte rendu, notes) sera supprimée définitivement.', 'Leurs {n} réunions (transcriptions, comptes rendus, notes) seront supprimées définitivement.')]
        : [tn(m, 'Leur réunion reste dans Sténo, sans projet.', 'Leurs {n} réunions restent dans Sténo, sans projet.')];
    return [...meetings, tn(n, 'Le contexte et les documents du projet sont supprimés.', 'Le contexte et les documents des projets sont supprimés.')];
  });

  const confirmLabel = $derived.by(() => {
    if (!projects) return tn(n, 'Supprimer {n} réunion', 'Supprimer {n} réunions');
    return withMeetings ? tn(n, 'Supprimer {n} projet et ses réunions', 'Supprimer {n} projets et leurs réunions') : tn(n, 'Supprimer {n} projet', 'Supprimer {n} projets');
  });

  async function submit() {
    const r = request;
    if (!r || !preview || !n || busy || !canConfirm) return;
    busy = true;
    try {
      // Only what the window listed; the core checks each one again.
      const out: BulkOutcome<string | number> =
        r.kind === 'meetings'
          ? await api.deleteMeetings(preview.deleted as string[])
          : await api.deleteProjects(preview.deleted as number[], withMeetings);
      const d = out.deleted.length;
      if (d) toast(r.kind === 'meetings' ? tn(d, '{n} réunion supprimée.', '{n} réunions supprimées.') : tn(d, '{n} projet supprimé.', '{n} projets supprimés.'), 'ok');
      if (out.skipped.length) {
        const names = out.skipped.map((s) => `${name(s)} (${reason(s)})`).join(', ');
        const k = out.skipped.length;
        toast(
          r.kind === 'meetings'
            ? tn(k, 'Non supprimée : {names}', 'Non supprimées : {names}', { names })
            : tn(k, 'Non supprimé : {names}', 'Non supprimés : {names}', { names }),
          'err',
        );
      }
      close();
      ondone?.(out.deleted);
    } catch (e) {
      toastError(e);
    } finally {
      busy = false;
    }
  }
</script>

<dialog bind:this={el} oncancel={(e) => { e.preventDefault(); close(); }} aria-labelledby="bulk-title" aria-describedby="bulk-message">
  {#if request}
    <form onsubmit={(e) => { e.preventDefault(); submit(); }}>
      <h2 id="bulk-title">{preview ? title : projects ? t('Supprimer les projets ?') : t('Supprimer les réunions ?')}</h2>
      {#if projects}
        <fieldset class="choice">
          <legend class="small muted">{t('Leurs réunions')}</legend>
          <label class="check"><input type="radio" name="bulk-meetings" checked={!withMeetings} onchange={() => choose(false)} /> {t('Les garder dans Sténo, sans projet')}</label>
          <label class="check"><input type="radio" name="bulk-meetings" checked={withMeetings} onchange={() => choose(true)} /> {t('Les supprimer aussi')}</label>
        </fieldset>
      {/if}
      <div id="bulk-message">
        {#if error}
          <p class="err small" role="alert">{error}</p>
        {:else if !preview}
          <p class="muted small">{t('Vérification de la sélection…')}</p>
        {:else}
          {#each message as line (line)}<p class="muted msg">{line}</p>{/each}
        {/if}
      </div>
      {#if preview?.skipped.length}
        {@const k = preview.skipped.length}
        <div class="skipped">
          <p class="small"><strong>
            {projects ? tn(k, '{n} projet ne sera pas supprimé :', '{n} projets ne seront pas supprimés :') : tn(k, '{n} réunion ne sera pas supprimée :', '{n} réunions ne seront pas supprimées :')}
          </strong></p>
          <ul class="scroll" aria-label={projects ? t('Projets laissés de côté') : t('Réunions laissées de côté')}>
            {#each preview.skipped as s (s.id)}
              <li><span class="ellipsis grow">{name(s)}</span><span class="faint small why">{reason(s)}</span></li>
            {/each}
          </ul>
        </div>
      {/if}
      {#if typeToConfirm}
        <!-- Same safeguard as deleting one project with its meetings (`typeToConfirm` in Dialogs). -->
        <label class="col small">
          <span>{t('Tapez')} <strong>{typeToConfirm}</strong> {t('pour confirmer :')}</span>
          <input class="input" bind:value={typed} autocomplete="off" inputmode="numeric" />
        </label>
      {/if}
      <div class="row actions">
        <!-- svelte-ignore a11y_autofocus (initial focus of a modal dialog, as the WAI-ARIA dialog pattern asks) -->
        <button type="button" class="btn" onclick={close} autofocus>{t('Annuler')}</button>
        <button type="submit" class="btn danger solid" disabled={busy || !n || !canConfirm}>{confirmLabel}</button>
      </div>
    </form>
  {/if}
</dialog>

<style>
  dialog {
    width: min(460px, calc(100vw - 32px));
    padding: 22px 22px 18px;
    border: 1px solid var(--line);
    border-radius: 16px;
    background: var(--surface);
    color: var(--text);
    box-shadow: var(--shadow);
  }
  dialog[open] { animation: pop 180ms var(--ease); }
  dialog::backdrop { background: rgba(15, 17, 23, 0.38); }
  @keyframes pop { from { opacity: 0; transform: translateY(6px) scale(0.98); } }
  form { display: flex; flex-direction: column; gap: 12px; }
  h2 { font-size: var(--fs-h3); }
  .msg { line-height: 1.55; }
  .choice { display: flex; flex-direction: column; gap: 6px; margin: 0; padding: 0; border: 0; }
  .choice legend { padding: 0; margin-bottom: 4px; }
  .skipped { display: flex; flex-direction: column; gap: 6px; padding: 10px 12px; border-radius: 10px; background: var(--surface-2); border: 1px solid var(--line); }
  .skipped ul { list-style: none; margin: 0; padding: 0; max-height: 180px; display: flex; flex-direction: column; gap: 4px; }
  .skipped li { display: flex; align-items: baseline; gap: 8px; min-width: 0; }
  .why { flex: none; }
  .err { color: var(--err); }
  .actions { justify-content: flex-end; gap: 8px; margin-top: 6px; }
</style>
