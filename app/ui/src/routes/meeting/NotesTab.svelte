<script lang="ts">
  import { onDestroy } from 'svelte';
  import { api } from '../../lib/api';
  import type { MeetingDetail, Note } from '../../lib/types';
  import { time } from '../../lib/format';
  import { confirmDialog, refocusList, toast, toastError } from '../../lib/ui.svelte';
  import Icon from '../../lib/components/Icon.svelte';
  import { t } from '../../lib/i18n.svelte';
  import { modKey } from '../../lib/platform';
  import { extractLabel, extractRoute } from '../../lib/extracts';
  import { navigate } from '../../lib/router.svelte';

  let { detail }: { detail: MeetingDetail } = $props();
  const m = $derived(detail.meeting);
  let draft = $state('');
  // What the user typed in a note and has not saved yet, by note id. The field shows it instead
  // of the note's text, so a reload of the meeting (a new `detail`) never overwrites it.
  let edits = $state<Record<number, string>>({});
  let list: HTMLElement | undefined = $state();
  /** Saved a moment after the last key, as on the Live screen (#469), and when the field is left. */
  const timers = new Map<number, ReturnType<typeof setTimeout>>();
  function typed(id: number, text: string) {
    edits[id] = text;
    clearTimeout(timers.get(id));
    timers.set(id, setTimeout(() => void save(id), 400));
  }
  let newNote: HTMLTextAreaElement | undefined = $state();

  async function add(e: SubmitEvent) {
    e.preventDefault();
    const text = draft.trim();
    if (!text) return;
    try {
      const n = await api.addNote(m.id, text);
      detail.notes.push(n);
      draft = '';
    } catch (err) {
      toastError(err);
    }
  }

  /** Saves the user's text of note `id`, if it differs from the stored one. */
  async function save(id: number) {
    clearTimeout(timers.get(id));
    timers.delete(id);
    if (!(id in edits)) return;
    const text = edits[id];
    const n = detail.notes.find((x) => x.id === id);
    if (n?.text === text) {
      delete edits[id];
      return;
    }
    try {
      await api.updateNote(id, text);
      // The note may have been reloaded meanwhile: update the current object, and keep the edit
      // if the user typed again while it was being saved.
      const cur = detail.notes.find((x) => x.id === id);
      if (cur) cur.text = text;
      if (edits[id] === text) delete edits[id];
    } catch (err) {
      toastError(err);
    }
  }

  /** Whether a note can become an extract: a marked moment outside an aside, placed on the transcript. */
  const extractable = (n: Note) => n.kind === 'mark' && !n.private && n.at_s != null && !m.confidential;

  /** "Save as an extract": the sentences around the marked moment, its label as the title. */
  async function saveExtract(n: Note) {
    try {
      const e = await api.createExtract(m.id, { noteId: n.id });
      toast(t('Extrait enregistré : {name}', { name: extractLabel(e) }), 'info', {
        action: { label: t('Voir'), run: () => navigate(extractRoute(e)) },
      });
    } catch (err) {
      toastError(err);
    }
  }

  async function remove(n: Note) {
    if (!(await confirmDialog({ title: t('Supprimer cette note ?'), message: n.text.slice(0, 140), confirm: t('Supprimer'), danger: true }))) return;
    try {
      await api.deleteNote(n.id);
      delete edits[n.id];
      const index = detail.notes.findIndex((x) => x.id === n.id);
      detail.notes = detail.notes.filter((x) => x.id !== n.id);
      // The focused button went with its note: focus the next note's, else the new note field.
      await refocusList(list, '[data-remove]', index, newNote);
    } catch (err) {
      toastError(err);
    }
  }

  function grow(el: HTMLTextAreaElement) {
    const fit = () => {
      el.style.height = 'auto';
      el.style.height = el.scrollHeight + 'px';
    };
    fit();
    el.addEventListener('input', fit);
    return { destroy: () => el.removeEventListener('input', fit) };
  }

  // A note deleted elsewhere (another window, an imported update) while the user was editing it:
  // their text moves to the new note box instead of being lost or saved into a missing note.
  $effect(() => {
    const ids = new Set(detail.notes.map((n) => n.id));
    const orphans = Object.keys(edits).map(Number).filter((id) => !ids.has(id));
    if (!orphans.length) return;
    const texts = orphans.map((id) => edits[id].trim()).filter(Boolean);
    for (const id of orphans) delete edits[id];
    if (!texts.length) return;
    draft = [draft.trim(), ...texts].filter(Boolean).join('\n\n');
    toast(t('La note que vous modifiiez a été supprimée ailleurs. Votre texte est dans le champ « Ajouter une note », prêt à être ajouté.'));
  });

  // Leaving the tab or the meeting does not blur the field: save what is still unsaved.
  onDestroy(() => {
    for (const id of Object.keys(edits).map(Number)) void save(id);
  });
</script>

<div class="wrap">
  <p class="faint small intro"><Icon name="info" size={13} />{t('Vos notes orientent le compte rendu : il suit leurs titres et les reprend dans « Mes notes », avec le passage de la transcription auquel elles se rapportent. Les notes prises pendant un aparté n’y figurent pas. Chaque modification est enregistrée.')}</p>
  <ul class="notes" bind:this={list}>
    {#each detail.notes as n (n.id)}
      <li>
        <div class="meta">
          <span>{time(n.ts)}</span>
          {#if n.source === 'voice'}<span class="src" title={t('Dictée à Sténo')}><Icon name="mic" size={11} /></span>{/if}
          {#if n.kind === 'mark'}<span class="src" title={t('Moment marqué')}><Icon name="clock" size={11} /></span>{/if}
          {#if n.private}<span class="src" title={t('Notée pendant un aparté : exclue du compte rendu')}><Icon name="lock" size={11} /></span>{/if}
        </div>
        <textarea class="note" rows="1" value={edits[n.id] ?? n.text} placeholder={n.kind === 'mark' ? t('Moment marqué — ajouter un libellé') : ''} oninput={(e) => typed(n.id, e.currentTarget.value)} onblur={() => save(n.id)} use:grow aria-label={n.kind === 'mark' ? t('Moment marqué à {time}', { time: time(n.ts) }) : t('Note de {time}', { time: time(n.ts) })}></textarea>
        <div class="acts">
          {#if extractable(n)}
            <button class="btn ghost sm icon" data-extract onclick={() => saveExtract(n)} aria-label={t('Enregistrer ce moment comme extrait')} title={t('Enregistrer comme extrait : les phrases dites 30 s avant et après')}><Icon name="flag" size={13} /></button>
          {/if}
          <button class="btn ghost sm icon del" data-remove onclick={() => remove(n)} aria-label={t('Supprimer la note')} title={t('Supprimer')}><Icon name="trash" size={13} /></button>
        </div>
      </li>
    {/each}
  </ul>
  <form class="add" onsubmit={add}>
    <textarea
      class="input"
      rows="2"
      bind:this={newNote}
      bind:value={draft}
      placeholder={t('Ajouter une note…  ({k} pour enregistrer)', { k: `${modKey}↩` })}
      aria-label={t('Nouvelle note')}
      onkeydown={(e) => { if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) { e.preventDefault(); e.currentTarget.form?.requestSubmit(); } }}
    ></textarea>
    <div class="row"><span class="grow"></span><button class="btn sm primary" disabled={!draft.trim()}>{t('Ajouter')}</button></div>
  </form>
</div>

<style>
  .wrap { padding: 18px 32px 48px; max-width: calc(72ch + 64px); }
  .intro { margin-bottom: 14px; display: flex; gap: 6px; align-items: flex-start; line-height: 1.5; }
  .intro :global(.icon) { margin-top: 2px; flex: none; }
  .notes { list-style: none; margin: 0 0 16px; padding: 4px 0; }
  .acts { display: flex; gap: 2px; margin-top: 4px; }
  .notes li { display: grid; grid-template-columns: 64px 1fr auto; gap: 8px; align-items: start; padding: 4px 0; border-bottom: 1px solid var(--line); }
  .notes li:last-child { border-bottom: 0; }
  .meta { display: flex; gap: 5px; align-items: center; color: var(--text-3); font-size: var(--fs-meta); padding-top: 9px; font-variant-numeric: tabular-nums; }
  .src { display: inline-grid; place-items: center; width: 18px; height: 18px; border-radius: 50%; background: var(--accent-soft); color: var(--accent-text); }
  .note {
    width: 100%;
    border: 1px solid transparent;
    border-radius: 8px;
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: var(--fs-body);
    line-height: 1.55;
    padding: 6px 8px;
    resize: none;
    overflow: hidden;
    transition: background var(--t-fast) var(--ease), border-color var(--t-fast) var(--ease), box-shadow var(--t-fast) var(--ease);
  }
  .note:hover { background: var(--hover); }
  .note:focus { outline: none; border-color: var(--focus); background: var(--surface); box-shadow: var(--ring); }
  .del { opacity: 0; transition: opacity var(--t-fast) var(--ease); }
  li:hover .del, .del:focus-visible { opacity: 1; }
  .add { display: flex; flex-direction: column; gap: 8px; padding: 12px; border-radius: 12px; background: var(--surface-2); border: 1px solid var(--line); }
  .add textarea { font-size: var(--fs-body); }
</style>
