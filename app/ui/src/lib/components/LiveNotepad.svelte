<script lang="ts">
  // Notepad during the meeting (#944): one line per note, each saved while it is typed (#469) and
  // placed by the core on the transcript's timeline. `#` headings and `-` list items keep the
  // user's outline, which the summary follows. "Mark this moment" adds a line without typing.
  // Keyboard only: Enter starts a new line, ↑/↓ move between lines, Backspace on an empty line
  // removes it, ⌘⇧M (Ctrl+Shift+M) marks the moment from anywhere on the Live screen.
  import { onDestroy, onMount, tick, untrack } from 'svelte';
  import { api, onEvent } from '../api';
  import type { Note } from '../types';
  import { timeS } from '../format';
  import { toastError } from '../ui.svelte';
  import { t } from '../i18n.svelte';
  import { modKey } from '../platform';
  import Icon from './Icon.svelte';

  /** `loaded`: the meeting's notes as the Live screen read them with its transcript, shown until they are read again. */
  let { meetingId, loaded, aside = false }: { meetingId: string; loaded: Note[]; aside?: boolean } = $props();

  /** Wait after the last key before a line is saved. */
  const SAVE_AFTER_MS = 400;

  let notes = $state<Note[]>([]);
  /** Text typed in a line and not saved yet, by note id: shown instead of the note's text, so a reload never overwrites it. */
  let edits = $state<Record<number, string>>({});
  const timers = new Map<number, ReturnType<typeof setTimeout>>();
  /** The line being typed at the bottom, and the note it already is in the core (created at the first character). */
  let draft = $state('');
  let draftId = $state<number | null>(null);
  let creating: Promise<void> | null = null;
  /** Lines finished with Enter while the bottom line's note was being created, in order. */
  let committed: string[] = [];
  let list: HTMLElement | undefined = $state();
  let draftField: HTMLTextAreaElement | undefined = $state();
  let loadedFor: string | null = null;

  const shown = $derived(notes.filter((n) => n.id !== draftId));
  const markKey = modKey === '⌘' ? '⌘⇧M' : 'Ctrl+Shift+M';

  /** Reads the notes again after one was added or deleted elsewhere (voice, shortcut, island). */
  async function load(id: string) {
    try {
      const d = await api.getMeeting(id);
      if (id === meetingId) notes = d.notes ?? [];
    } catch (e) {
      toastError(e);
    }
  }

  // Only a change of meeting starts over: the Live screen's copy may be older than what was typed since.
  $effect(() => {
    const id = meetingId;
    untrack(() => {
      if (id === loadedFor) return;
      loadedFor = id;
      draft = '';
      draftId = null;
      creating = null;
      committed = [];
      edits = {};
      notes = loaded.map((n) => ({ ...n }));
      void load(id);
    });
  });

  // The Live screen read them again (the event stream came back): a newer copy than ours.
  let seen: Note[] | null = null;
  $effect(() => {
    const list = loaded;
    untrack(() => {
      if (seen === null || list === seen) return void (seen = list);
      seen = list;
      if (meetingId === loadedFor) notes = list.map((n) => ({ ...n }));
    });
  });

  onMount(() => {
    const offs = [
      onEvent('steno://notes', ({ meeting_id }) => {
        if (meeting_id === meetingId) void load(meetingId);
      }),
    ];
    return () => offs.forEach((off) => off());
  });

  /** Saves the user's text of note `id` now, if it differs from the stored one. */
  async function save(id: number) {
    clearTimeout(timers.get(id));
    timers.delete(id);
    if (!(id in edits)) return;
    const text = edits[id];
    const n = notes.find((x) => x.id === id);
    if (n?.text === text) {
      delete edits[id];
      return;
    }
    try {
      await api.updateNote(id, text);
      const cur = notes.find((x) => x.id === id);
      if (cur) cur.text = text;
      // Typed again while it was being saved: that edit stays for the next save.
      if (edits[id] === text) delete edits[id];
    } catch (e) {
      toastError(e);
    }
  }

  function edit(id: number, text: string) {
    edits[id] = text;
    clearTimeout(timers.get(id));
    timers.set(id, setTimeout(() => void save(id), SAVE_AFTER_MS));
  }

  /** The bottom line changed: the first character creates its note, the next ones save it. */
  function typeDraft(text: string) {
    draft = text;
    if (draftId !== null) {
      if (!text.trim()) return void dropDraft();
      return edit(draftId, text);
    }
    if (!text.trim() || creating) return;
    creating = create(text).finally(() => (creating = null));
  }

  /**
   * Creates the bottom line's note, then catches up with what happened meanwhile: lines finished
   * with Enter before the core answered (`committed`, in order) and the line being typed now.
   */
  async function create(text: string): Promise<void> {
    let n: Note;
    try {
      n = await api.addNote(meetingId, text);
    } catch (e) {
      toastError(e);
      committed = [];
      return;
    }
    notes.push(n);
    if (!committed.length) {
      draftId = n.id;
      if (draft !== n.text) {
        if (draft.trim()) edit(n.id, draft);
        else await dropDraft();
      }
      return;
    }
    // Enter came first: the note is a line of the list now.
    const [first, ...rest] = committed;
    committed = [];
    if (first !== n.text) {
      edits[n.id] = first;
      void save(n.id);
    }
    for (const line of rest) {
      try {
        notes.push(await api.addNote(meetingId, line));
      } catch (e) {
        toastError(e);
      }
    }
    // What is being typed since becomes the next bottom line's note.
    if (draft.trim()) await create(draft);
  }

  /** The bottom line was emptied: its note goes. */
  async function dropDraft() {
    const id = draftId;
    if (id === null) return;
    draftId = null;
    clearTimeout(timers.get(id));
    delete edits[id];
    notes = notes.filter((n) => n.id !== id);
    try {
      await api.deleteNote(id);
    } catch (e) {
      toastError(e);
    }
  }

  /** Enter on the bottom line: the line joins the notes, a new one starts. */
  async function commitDraft() {
    // Synchronous, so that what is typed right after goes to the next line.
    const text = draft;
    draft = '';
    if (creating) {
      if (text.trim()) committed.push(text);
      return;
    }
    const id = draftId;
    if (id === null) return;
    draftId = null;
    if (text.trim()) {
      edits[id] = text;
      void save(id);
    } else {
      notes = notes.filter((n) => n.id !== id);
      void api.deleteNote(id).catch(toastError);
    }
    await tick();
    list?.scrollTo?.({ top: list.scrollHeight });
  }

  async function remove(n: Note, focusIndex: number) {
    clearTimeout(timers.get(n.id));
    delete edits[n.id];
    notes = notes.filter((x) => x.id !== n.id);
    try {
      await api.deleteNote(n.id);
    } catch (e) {
      toastError(e);
    }
    await tick();
    focusLine(focusIndex);
  }

  /** Focuses line `index` of the shown notes (its end), or the bottom line past the last one. */
  function focusLine(index: number) {
    const fields = [...(list?.querySelectorAll<HTMLTextAreaElement>('textarea[data-line]') ?? [])];
    const el = index >= 0 && index < fields.length ? fields[index] : draftField;
    if (!el) return;
    el.focus();
    el.setSelectionRange(el.value.length, el.value.length);
  }

  function lineKeys(e: KeyboardEvent, n: Note, index: number) {
    const el = e.currentTarget as HTMLTextAreaElement;
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      void save(n.id);
      focusLine(shown.length);
    } else if (e.key === 'Backspace' && el.value === '' && !n.private) {
      e.preventDefault();
      void remove(n, Math.max(0, index - 1));
    } else if (e.key === 'ArrowUp' && el.selectionStart === 0 && index > 0) {
      e.preventDefault();
      focusLine(index - 1);
    } else if (e.key === 'ArrowDown' && el.selectionEnd === el.value.length) {
      e.preventDefault();
      focusLine(index + 1);
    }
  }

  function draftKeys(e: KeyboardEvent) {
    const el = e.currentTarget as HTMLTextAreaElement;
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      void commitDraft();
    } else if (e.key === 'ArrowUp' && el.selectionStart === 0 && shown.length) {
      e.preventDefault();
      focusLine(shown.length - 1);
    }
  }

  let marking = false;
  async function mark() {
    if (marking) return;
    marking = true;
    try {
      const n = await api.markMoment(meetingId);
      if (!notes.some((x) => x.id === n.id)) notes.push(n);
      await tick();
      list?.scrollTo?.({ top: list.scrollHeight });
    } catch (e) {
      toastError(e);
    } finally {
      marking = false;
    }
  }

  function windowKeys(e: KeyboardEvent) {
    if ((e.metaKey || e.ctrlKey) && e.shiftKey && !e.altKey && e.key.toLowerCase() === 'm') {
      e.preventDefault();
      void mark();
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

  /** How a line reads: a heading, a list item, or plain text. */
  const shape = (text: string) => (/^#{1,6}\s/.test(text) ? 'heading' : /^\s*[-*]\s/.test(text) ? 'item' : 'plain');

  // Leaving the Live screen: what is still waiting is saved now.
  onDestroy(() => {
    for (const id of Object.keys(edits).map(Number)) void save(id);
  });
</script>

<svelte:window onkeydown={windowKeys} />

<section class="pad" aria-label={t('Notes de la réunion')}>
  <div class="head">
    <h2 class="label">{t('Notes')}</h2>
    <button class="btn sm ghost markbtn" onclick={mark} title={t('Ajoute une ligne à l’heure actuelle de la transcription ({k})', { k: markKey })}>
      <Icon name="clock" size={13} />{t('Marquer ce moment')}
    </button>
  </div>
  <ol class="lines scroll" bind:this={list}>
    {#each shown as n, i (n.id)}
      <li class={shape(edits[n.id] ?? n.text)} class:mark={n.kind === 'mark'} class:private={n.private}>
        <time class="ts" datetime={n.ts}>{timeS(n.ts)}</time>
        {#if n.kind === 'mark'}<span class="flag" title={t('Moment marqué')}><Icon name="clock" size={12} /></span>{/if}
        {#if n.private}<span class="flag" title={t('Notée pendant un aparté : exclue du compte rendu')}><Icon name="lock" size={12} /></span>{/if}
        <textarea
          data-line
          rows="1"
          value={edits[n.id] ?? n.text}
          placeholder={n.kind === 'mark' ? t('Moment marqué — ajouter un libellé') : ''}
          oninput={(e) => edit(n.id, e.currentTarget.value)}
          onblur={() => save(n.id)}
          onkeydown={(e) => lineKeys(e, n, i)}
          use:grow
          aria-label={n.kind === 'mark' ? t('Moment marqué à {time}', { time: timeS(n.ts) }) : t('Note de {time}', { time: timeS(n.ts) })}
        ></textarea>
      </li>
    {/each}
  </ol>
  <textarea
    class="draft"
    rows="1"
    bind:this={draftField}
    value={draft}
    oninput={(e) => typeDraft(e.currentTarget.value)}
    onkeydown={draftKeys}
    use:grow
    placeholder={t('Noter quelque chose…')}
    aria-label={t('Nouvelle note')}
  ></textarea>
  <p class="hint tiny faint">
    {#if aside}<Icon name="lock" size={11} />{t('Aparté : vos notes restent privées et hors du compte rendu.')}
    {:else}{t('Entrée : nouvelle ligne · « # » titre · « - » liste · {k} : marquer ce moment', { k: markKey })}{/if}
  </p>
</section>

<style>
  .pad { display: flex; flex-direction: column; gap: 6px; padding: 14px 16px 12px; border-bottom: 1px solid var(--line); min-height: 0; max-height: 46%; }
  .head { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  .head h2 { margin: 0; }
  .markbtn { gap: 5px; }
  .lines { list-style: none; margin: 0; padding: 0; min-height: 0; overflow: auto; }
  .lines li { display: grid; grid-template-columns: 54px auto 1fr; align-items: start; column-gap: 4px; }
  .ts { font-size: var(--fs-micro); color: var(--text-3); line-height: 26px; font-variant-numeric: tabular-nums; grid-column: 1; }
  .flag { grid-column: 2; display: inline-grid; place-items: center; height: 26px; color: var(--text-3); }
  textarea[data-line] { grid-column: 3; }
  li:not(.mark):not(.private) textarea[data-line] { grid-column: 2 / 4; }
  textarea {
    width: 100%;
    border: 1px solid transparent;
    border-radius: 7px;
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: var(--fs-ui);
    line-height: 1.45;
    padding: 3px 6px;
    resize: none;
    overflow: hidden;
  }
  textarea:hover { background: var(--hover); }
  textarea:focus { outline: none; border-color: var(--focus); background: var(--surface); box-shadow: var(--ring); }
  li.heading textarea { font-weight: 650; }
  li.item textarea { padding-left: 14px; }
  li.mark textarea { color: var(--accent-text); }
  li.private textarea { color: var(--text-2); font-style: italic; }
  .draft { border-color: var(--line); background: var(--surface); }
  .hint { display: flex; align-items: center; gap: 4px; }
</style>
