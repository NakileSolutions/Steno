<script lang="ts">
  // Settings → AI agent → Local AI: the catalogue of local models (`agent/local-models.json`),
  // which ones this machine can run, download on demand (size shown first, progress, cancel,
  // checksum checked by the core), delete, and the one used for the summaries.
  import { onMount } from 'svelte';
  import { api, onEvent, onResync } from '../../lib/api';
  import type { LocalModelEntry, LocalModelStatus, Settings } from '../../lib/types';
  import { toastError } from '../../lib/ui.svelte';
  import { refreshCapabilities } from '../../lib/capabilities.svelte';
  import Icon from '../../lib/components/Icon.svelte';
  import { t, tk } from '../../lib/i18n.svelte';

  let { settings = $bindable() }: { settings: Settings } = $props();
  let status = $state<LocalModelStatus | null>(null);
  let busy = $state<string | null>(null);

  async function load() {
    try {
      status = await api.localModelStatus();
    } catch (e) {
      toastError(e);
    }
  }
  onMount(() => {
    void load();
    const uns = [
      onEvent('steno://local-model', (d) => {
        if (status) status.download = d;
        if (d.state !== 'downloading' && d.state !== 'verifying') void load();
      }),
      // A download may have progressed or ended while the event stream was down.
      onResync(() => void load()),
    ];
    return () => uns.forEach((u) => u());
  });

  const CLASS: Record<string, string> = { fast: tk('Rapide'), balanced: tk('Équilibré'), best: tk('Meilleure qualité') };
  const gb = (bytes: number) => (bytes / 1e9).toLocaleString(undefined, { maximumFractionDigits: 1 });
  const active = $derived(settings.agent.local_model || status?.active || '');
  /** Families of the catalogue, in its order: each one is shown, the user picks a model. */
  const families = $derived([...new Set((status?.models ?? []).map((m) => m.family))]);
  const dl = $derived(status?.download ?? null);
  const downloading = (id: string) => !!dl && dl.model === id && (dl.state === 'downloading' || dl.state === 'verifying');
  const machine = $derived.by(() => {
    const m = status?.machine;
    if (!m) return '';
    const ram = m.ram_gb ? t('{n} Go de mémoire', { n: m.ram_gb }) : t('mémoire inconnue');
    const chip = m.apple_silicon ? 'Apple Silicon (GPU)' : t('processeur, {n} cœurs', { n: m.cores });
    return `${ram}, ${chip}`;
  });

  function verdict(e: LocalModelEntry): string {
    if (e.verdict === 'insufficient')
      return status?.machine.cpu_supported === false
        ? t('Ce processeur ne peut pas le faire tourner (AVX2 nécessaire).')
        : t('Trop gros pour cet ordinateur : {n} Go de mémoire nécessaires.', { n: e.min_ram_gb });
    if (e.verdict === 'slow') return t('Tourne sur le processeur : environ {n} min par réunion de 45 min.', { n: e.minutes_per_meeting ?? '?' });
    return t('Environ {n} min par réunion de 45 min.', { n: e.minutes_per_meeting ?? '?' });
  }

  async function download(e: LocalModelEntry) {
    busy = e.id;
    try {
      status = await api.downloadLocalModel(e.id);
    } catch (err) {
      toastError(err);
    } finally {
      busy = null;
    }
  }

  async function remove(e: LocalModelEntry) {
    busy = e.id;
    try {
      status = await api.deleteLocalModel(e.id);
      void refreshCapabilities();
    } catch (err) {
      toastError(err);
    } finally {
      busy = null;
    }
  }
</script>

<h2 class="group-title" id="local-ai">{t('IA locale (comptes rendus)')} <span class="badge warn" data-experimental>{t('Expérimental')}</span></h2>
<div class="card-group" data-section="local-models">
  <p class="small muted" role="note" data-experimental-note><Icon name="info" size={13} /> {t('Expérimental : la qualité des comptes rendus n’est pas encore mesurée, et le modèle par défaut peut changer.')}</p>
  <p class="lead small">
    {t('Un modèle qui tourne sur cet ordinateur rédige les comptes rendus, sans connexion ni abonnement : rien ne sort de l’ordinateur. Il ne répond à aucune question, ne corrèle pas avec le code et ne vérifie pas les actions : ces usages restent à votre agent IA.')}
  </p>
  <p class="faint small">
    {t('Pour l’utiliser : choisissez « IA locale » comme agent par défaut, ou pour l’usage « Compte rendu » dans Modèles et réflexion. Rien n’est téléchargé tant que vous ne le demandez pas.')}
  </p>
  {#if status}
    <p class="small muted" data-machine><Icon name="info" size={13} /> {t('Cet ordinateur : {m}.', { m: machine })}</p>
    {#if status.catalog_overridden}
      <p class="warnline small" role="status"><Icon name="warn" size={13} />{t('Catalogue des modèles remplacé par agent/local-models.json du dossier des données : vérifiez d’où viennent ces modèles.')}</p>
    {/if}
    {#if !status.helper}
      <p class="warnline small" role="status"><Icon name="warn" size={13} />{t('Programme steno-llm introuvable : réinstallez Sténo pour utiliser l’IA locale.')}</p>
    {/if}
    <div class="models" role="radiogroup" aria-label={t('Modèle local utilisé')}>
      {#each families as family (family)}
      <h3 class="family small" data-family={family}>{family || t('Autres modèles')}</h3>
      {#each status.models.filter((m) => m.family === family) as e (e.id)}
        <div class="model" class:sel={active === e.id} class:off={e.verdict === 'insufficient'} data-model={e.id}>
          <label class="pick">
            <input type="radio" name="local-model" value={e.id} checked={active === e.id} onchange={() => (settings.agent.local_model = e.id)} />
            <span class="grow">
              <span class="row nm">
                <strong>{e.name}</strong>
                <span class="badge outline">{CLASS[e.size_class] ? t(CLASS[e.size_class]) : e.size_class}</span>
                {#if e.installed}<span class="badge ok">{t('Téléchargé')}</span>{/if}
              </span>
              <span class="faint small meta">
                {t('{size} Go à télécharger', { size: gb(e.size) })} · {t('{n} Go de mémoire', { n: e.min_ram_gb })} · {e.languages.join(', ').toUpperCase()} · {e.license} · {e.author}
              </span>
              <span class="faint small meta">
                {#if e.quality}{t('Qualité mesurée : {s}/100', { s: Math.round(e.quality.score) })}{#if !e.quality.passed} · {t('sous le seuil')}{/if}{:else}{t('Qualité non mesurée')}{/if}
              </span>
              <span class="small meta" class:bad={e.verdict === 'insufficient'}>{verdict(e)}</span>
            </span>
          </label>
          <div class="acts">
            {#if downloading(e.id) && dl}
              <span class="prog small tnum" role="status">
                {dl.state === 'verifying' ? t('Vérification…') : t('{p} %', { p: Math.floor((dl.received / Math.max(1, dl.total)) * 100) })}
              </span>
              <progress max={dl.total} value={dl.received} aria-label={t('Téléchargement de {name}', { name: e.name })}></progress>
              <button class="btn sm ghost" onclick={() => remove(e)} disabled={dl.state === 'verifying'}>{t('Annuler')}</button>
            {:else if e.installed}
              <button class="btn sm ghost" onclick={() => remove(e)} disabled={busy === e.id} aria-label={t('Supprimer {name}', { name: e.name })}><Icon name="trash" size={13} />{t('Supprimer')}</button>
            {:else}
              <button class="btn sm" onclick={() => download(e)} disabled={busy === e.id || downloading(e.id)}>
                <Icon name="download" size={13} />{t('Télécharger ({size} Go)', { size: gb(e.size) })}
              </button>
            {/if}
          </div>
          {#if dl && dl.model === e.id && dl.state === 'failed'}<p class="warnline small" role="alert">{dl.error}</p>{/if}
        </div>
      {/each}
      {/each}
    </div>
  {:else}
    <p class="faint small">{t('Vérification…')}</p>
  {/if}
</div>

<style>
  .group-title { margin: 28px 0 8px 4px; font-size: var(--fs-meta); font-weight: 600; color: var(--text-2); letter-spacing: 0.01em; }
  .card-group { background: var(--surface); border: 1px solid var(--line); border-radius: var(--radius-lg); box-shadow: var(--shadow-sm); padding: 14px 16px 16px; display: flex; flex-direction: column; gap: 10px; }
  .lead { line-height: 1.5; color: var(--text-2); }
  .models { display: flex; flex-direction: column; gap: 6px; }
  .family { margin: 6px 0 0; font-weight: 600; color: var(--text-2); }
  .model { display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 8px 12px; align-items: center; padding: 10px 12px; border: 1px solid var(--line); border-radius: 10px; }
  .model.sel { background: var(--accent-soft); border-color: var(--accent-line); }
  .model.off { opacity: 0.75; }
  .model > .warnline { grid-column: 1 / -1; margin: 0; }
  .pick { display: flex; align-items: flex-start; gap: 10px; min-width: 0; }
  .pick input { margin-top: 3px; }
  .nm { gap: 8px; flex-wrap: wrap; }
  .meta { display: block; margin-top: 2px; }
  .bad { color: var(--warn); }
  .acts { display: flex; align-items: center; gap: 8px; }
  .acts progress { width: 90px; }
  .prog { min-width: 3.5em; text-align: right; }
  .warnline { display: flex; gap: 6px; align-items: flex-start; color: var(--warn); }
</style>
