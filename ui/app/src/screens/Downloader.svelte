<script lang="ts">
  // Downloader: search a source (or paste a link it handles), download in the chosen format, and
  // watch the queue. AMP Verse ships no sources; today they come from AMP_TRUSTED_PROVIDERS on the server.
  import { onMount } from 'svelte'
  import { Pill, SearchField } from '@amp/kit'
  import type { Job } from '@amp/api/downloader'
  import { call } from '../lib/engine'

  interface Result { item: string, title?: string }
  const FORMATS = [['Original', 'Original file'], ['MP3', 'MP3'], ['M4A', 'M4A (AAC)']] as const
  const ACTIVE = new Set(['Queued', 'Downloading', 'Converting', 'Canceling'])

  let providers: string[] = $state([])
  let provider = $state('')
  let phase: 'loading' | 'ready' | 'error' = $state('loading')
  let query = $state('')
  let results: Result[] = $state([])
  let searched = $state('')
  let searching = $state(false)
  let format = $state('Original')
  let jobs: Job[] = $state([])
  let started: Record<string, number> = $state({})
  let note = $state('')

  async function load() {
    try {
      providers = await call<string[]>('downloader', 'providers')
      if (!providers.includes(provider)) provider = providers[0] ?? ''
      phase = 'ready'
    } catch { phase = 'error' }
  }
  async function poll() { try { jobs = await call<Job[]>('downloader', 'queue') } catch { /* keep last */ } }
  onMount(() => {
    load(); poll()
    // The Downloader has no announcements yet; check the queue every 1.5 s while this screen is open.
    const t = setInterval(poll, 1500)
    return () => clearInterval(t)
  })

  let noteTimer: ReturnType<typeof setTimeout> | undefined
  function say(t: string) { note = t; clearTimeout(noteTimer); noteTimer = setTimeout(() => (note = ''), 8000) }

  async function search() {
    const q = query.trim()
    if (!q || !provider) return
    searching = true
    try { results = await call<Result[]>('downloader', 'search', { provider, query: q }); searched = q }
    catch { results = []; searched = q; say(`${provider} couldn't search right now. Try again, or paste a link instead.`) }
    searching = false
  }
  async function download(r: Result) {
    try {
      const { job } = await call<{ job: number }>('downloader', 'download', { provider, item: r.item, format: format === 'Original' ? null : format })
      started[r.item] = job
      poll()
    } catch (e) {
      const m = (e as Error).message
      say(/converter/i.test(m) ? 'MP3 and M4A need the converter, which isn\'t installed. Choose Original file, or add the converter.' : m || 'Couldn\'t start that download.')
    }
  }
  async function cancel(job: number) {
    try { await call('downloader', 'cancel', { job }); poll() } catch { say('Couldn\'t cancel that download.') }
  }
  const tone = (p: string) => p === 'Finished' ? 'ok' : p === 'Failed' || p === 'Interrupted' ? 'danger' : p === 'Canceled' ? 'muted' : 'info'
  const PHASES: Record<string, string> = { Queued: 'Waiting', Downloading: 'Downloading', Converting: 'Converting', Canceling: 'Canceling', Finished: 'Done', Failed: 'Failed', Canceled: 'Canceled', Interrupted: 'Stopped when the app closed' }
  const running = $derived(jobs.filter(j => ACTIVE.has(j.phase)))
  const label = (r: Result) => r.title || r.item
</script>

<div class="dl">
  {#if note}<p class="note" role="status">{note}</p>{/if}

  {#if phase === 'loading'}<p class="dim">Loading sources…</p>
  {:else if phase === 'error'}<p class="dim">Couldn't reach the Downloader. <button class="link" onclick={load}>Try again</button></p>
  {:else if !providers.length}
    <div class="empty">
      <b>No download sources yet</b>
      <span>Downloader gets music through sources: small programs you choose and trust. AMP Verse doesn't include any. In this version a source has to be set up on the server; installing sources from Manage add-ons, or from your circles, is coming.</span>
    </div>
  {:else}
    <section class="panel" aria-label="Search">
      <div class="row">
        <label class="field"><span>Source</span>
          <select bind:value={provider} onchange={() => { results = []; searched = '' }}>
            {#each providers as p}<option value={p}>{p}</option>{/each}
          </select>
        </label>
        <label class="field"><span>Save as</span>
          <select bind:value={format}>{#each FORMATS as [id, name]}<option value={id}>{name}</option>{/each}</select>
        </label>
      </div>
      <form class="row" onsubmit={e => { e.preventDefault(); search() }}>
        <div class="grow"><SearchField bind:value={query} placeholder="Search {provider}, or paste a link" label="Search {provider} or paste a link" /></div>
        <button class="amp-btn primary" disabled={!query.trim() || searching}>{searching ? 'Searching…' : 'Search'}</button>
      </form>
      {#if searched && !searching}
        {#if results.length}
          <ul class="rows">
            {#each results as r (r.item)}
              <li>
                <div><b title={label(r)}>{label(r)}</b>{#if r.title}<span title={r.item}>{r.item}</span>{/if}</div>
                {#if started[r.item] != null}<Pill tone="info">In the queue</Pill>
                {:else}<button class="amp-btn small" onclick={() => download(r)} aria-label="Download {label(r)}">Download</button>{/if}
              </li>
            {/each}
          </ul>
        {:else}<p class="dim">Nothing found for “{searched}”.</p>{/if}
      {/if}
    </section>
  {/if}

  <section class="panel" aria-labelledby="q">
    <header><h2 id="q">Downloads</h2>{#if running.length}<Pill tone="info">{running.length} running</Pill>{/if}</header>
    {#if jobs.length}
      <ul class="rows">
        {#each [...jobs].reverse() as j (j.job)}
          <li>
            <div>
              <b>Download {j.job}</b>
              <span>{j.total ? `${j.done} of ${j.total}` : ''}{j.failed ? ` · ${j.failed} failed` : ''}</span>
              {#if ACTIVE.has(j.phase) && j.total}<progress max={j.total} value={j.done} aria-label="Download {j.job} progress"></progress>{/if}
            </div>
            <Pill tone={tone(j.phase)}>{PHASES[j.phase] ?? j.phase}</Pill>
            {#if ACTIVE.has(j.phase) && j.phase !== 'Canceling'}<button class="amp-btn small ghost" onclick={() => cancel(j.job)}>Cancel</button>{/if}
          </li>
        {/each}
      </ul>
      <p class="fine">Finished downloads are saved in AMP Verse's downloads folder.</p>
    {:else}<p class="dim">Nothing downloaded yet.</p>{/if}
  </section>
  <p class="fine">Only download music you have the right to. Source add-ons aren't made or reviewed by AMP Verse.</p>
</div>

<style>
  .dl { flex: 1 1 100%; box-sizing: border-box; display: flex; flex-direction: column; gap: 14px; padding: 20px 24px 32px; max-width: 900px; }
  @media (max-width: 720px) { .dl { padding: 12px 12px 24px; } }
  .panel { display: flex; flex-direction: column; gap: 12px; padding: 16px; border-radius: var(--amp-radius-lg); background: var(--amp-panel); border: 1px solid var(--amp-line); }
  header { display: flex; align-items: center; gap: 10px; }
  h2 { margin: 0; font-size: 16px; }
  .row { display: flex; gap: 10px; align-items: flex-end; flex-wrap: wrap; margin: 0; }
  .grow { flex: 1 1 260px; }
  .field { display: flex; flex-direction: column; gap: 4px; font-size: 12px; color: var(--amp-text-dim); min-width: 180px; }
  select { font: inherit; font-size: 14px; padding: 8px 10px; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-field); color: var(--amp-text); }
  .rows { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
  .rows li { display: flex; align-items: center; gap: 10px; padding: 8px 10px; border-radius: var(--amp-radius-sm); background: var(--amp-bg); }
  .rows li > div { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  b, li span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  li span { font-size: 12px; color: var(--amp-text-dim); }
  progress { width: 100%; height: 6px; accent-color: var(--amp-accent); }
  .ghost { background: transparent; }
  .note { margin: 0; padding: 10px 12px; border-radius: var(--amp-radius); background: color-mix(in srgb, var(--amp-warn) 14%, transparent); color: var(--amp-warn-soft); font-size: 13px; }
  .dim { margin: 0; color: var(--amp-text-dim); font-size: 13px; }
  .fine { margin: 0; font-size: 12px; color: var(--amp-text-dim); }
  .empty { display: flex; flex-direction: column; align-items: flex-start; gap: 8px; padding: 24px; border-radius: var(--amp-radius-lg); background: var(--amp-panel); }
  .empty span { color: var(--amp-text-soft); font-size: 13px; max-width: 560px; }
  .link { background: none; border: 0; padding: 0; font: inherit; color: var(--amp-accent); text-decoration: underline; cursor: pointer; }
</style>
