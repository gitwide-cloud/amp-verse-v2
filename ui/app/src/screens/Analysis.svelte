<script lang="ts">
  import { analyseWaiting } from '../lib/analyse'
  // Genius: what's waiting, song identification setup, and what it has learned.
  import { onMount } from 'svelte'
  import MusicOrganizer from '../components/MusicOrganizer.svelte'
  import { call, listen, EngineError } from '../lib/engine'
  import type { Page, SongRow } from '@amp/api/library'

  interface Job { id: string, priority: string, stage: string }
  interface Setup { online: boolean, key: string, write_tags: boolean, organize: boolean, registration_url: string, first_run: boolean }
  let available = $state(true)
  let jobs: Job[] = $state.raw([])
  const stages = $derived(new Map(jobs.map(job => [job.id, job.stage])))
  const limit = 50
  let offset = $state(0)
  let page: Page | null = $state.raw(null)
  let problem = $state('')
  let requestId = 0
  let analysed = $state(0)
  async function showPage(start: number) {
    const id = ++requestId
    try {
      const result = await call<Page>('library', 'songs', { offset: start, limit })
      if (id !== requestId) return
      page = result
      offset = start
      problem = ''
    } catch (e) {
      if (id === requestId) problem = (e as Error).message
    }
  }
  function status(song: SongRow) {
    const stage = stages.get(song.id)
    if (song.analysis === 'running') return stage ? 'Running · ' + stage : 'Running'
    if (stage) return stage === 'queued' ? 'Queued' : 'Queued · ' + stage
    if (song.analysis === 'failed') return song.analysis_error || 'Failed'
    if (song.analysis === 'waiting') return 'Waiting'
    return 'Done'
  }
  let setup: Setup | null = $state(null)
  let learning: { corrections: number, outbox: number } | null = $state(null)
  let waiting = $state(0)
  let key = $state('')
  let note = $state('')
  let busy = $state(false)

  // Each part loads on its own: one refusal (a paired PC asking its server) must not blank the rest.
  let setupProblem = $state('')
  async function load() {
    const part = async (fn: () => Promise<void>, onError?: (e: unknown) => void) => {
      try { await fn() } catch (e) { if (e instanceof EngineError && e.missing) available = false; else onError?.(e) }
    }
    await Promise.all([
      part(async () => {
        jobs = await call<Job[]>('genius', 'queue')
      }, e => (note = (e as Error).message)),
      part(async () => { setup = await call<Setup>('genius', 'setup_status'); setupProblem = '' }, e => (setupProblem = (e as Error).message)),
      part(async () => { learning = await call('genius', 'learning.status') }),
      part(async () => {
        const stats = await call<{ waiting?: number, analysed?: number }>('library', 'stats')
        waiting = stats.waiting ?? 0
        analysed = stats.analysed ?? 0
      }),
      showPage(offset),
    ])
  }
  onMount(() => {
    void load()
    let timer: ReturnType<typeof setTimeout> | undefined
    const stop = listen(['genius.progress', 'genius.done', 'genius.relearned', 'library.changed'], () => {
      timer ??= setTimeout(() => { timer = undefined; void load() }, 3000)
    })
    return () => { clearTimeout(timer); stop() }
  })

  async function act(fn: () => Promise<unknown>, done = '') { busy = true; note = ''; try { await fn(); note = done; await load() } catch (e) { note = (e as Error).message } finally { busy = false } }
  const analyzeAll = analyseWaiting
  const saveSetup = (online: boolean, extra: Record<string, unknown> = {}) => act(async () => {
    try {
    const k = key.trim()
    setup = await call<Setup>('genius', 'setup', { online, write_tags: setup?.write_tags ?? false, organize: setup?.organize ?? false, ...(k ? { key: k } : {}), ...extra })
    key = ''
    } catch (e) {
      if (/invalid api key/i.test((e as Error).message)) throw new Error('AcoustID didn\'t accept that key. It needs an application key (Register an application below), not the key from your account page.')
      throw e
    }
  }, online && key.trim() ? 'Key works ✓' : 'Saved.')
</script>

<MusicOrganizer />
{#if !available}
  <section class="panel"><h2>Analysis</h2><p class="amp-help">Genius is unavailable. On a phone, connect to your server for analysis.</p></section>
{:else}
  <div class="grid">
    <section class="panel library">
      <h2>Analysis library</h2>
      <p class="amp-help">{jobs.length ? `${jobs.length} working or queued` : 'Nothing running.'} · {waiting} waiting · {analysed} done</p>
      {#if note}<p class="amp-help" role="status">{note}</p>{/if}
      <div class="row">
        <button class="amp-btn primary" disabled={busy} onclick={() => act(async () => { const n = await analyzeAll(); note = n ? `Queued ${n} songs.` : 'Everything is already analysed.' })}>Analyse waiting songs</button>
        <button class="amp-btn" disabled={busy} onclick={() => act(() => call('genius', 'undo'), 'Undid the last file change.')}>Undo last file change</button>
      </div>
      {#if problem}<p role="alert">{problem} <button class="amp-btn" onclick={() => showPage(offset)}>Retry</button></p>
      {:else if !page}<p class="amp-help">Loading songs…</p>
      {:else if !page.total}<p class="amp-help">No songs yet.</p>
      {:else}
        <ul aria-label="Song analysis status">
          {#each page.songs as song (song.id)}
            <li><span class="t">{song.title}{song.artist ? ' · ' + song.artist : ''}</span><span class="stage">{status(song)}</span>
              {#if !song.id.startsWith('server:')}<a class="link" href={'#/library/songs/edit/' + encodeURIComponent(song.id)} aria-label={'Edit ' + song.title}>Edit</a>{/if}</li>
          {/each}
        </ul>
        <div class="row">
          <button class="amp-btn small" disabled={!offset} onclick={() => showPage(Math.max(0, offset - limit))}>Previous</button>
          <span class="amp-help">{offset + 1}–{offset + page.songs.length} of {page.total}</span>
          <button class="amp-btn small" disabled={offset + limit >= page.total} onclick={() => showPage(offset + limit)}>Next</button>
        </div>
      {/if}
    </section>

    <section class="panel">
      <h2>Identify songs online</h2>
      {#if !setup && setupProblem}
        <p class="amp-help">This computer uses your AMP Verse server for analysis, so identifying songs online is set up there: Remote › Server settings, then Library › Analysis.</p>
        <p class="amp-help dim">({setupProblem})</p>
      {/if}
      {#if setup}
        <p class="amp-help">Looks songs up on MusicBrainz to fix names, tags and artwork. Only song details and an audio fingerprint are sent, never the audio.</p>
        <label class="check"><input type="checkbox" checked={setup.online} disabled={busy} onchange={e => saveSetup(e.currentTarget.checked)} /> Identify songs online</label>
        {#if setup.online}
          <p class="amp-help">AcoustID key: <b>{setup.key === 'set' ? 'set ✓' : 'not set'}</b>. Without it, songs with good tags are still found; messy files need the key.</p>
          <div class="row">
            <input class="amp-field" placeholder="Paste your AcoustID application key" type="password" bind:value={key} autocomplete="off" />
            <button class="amp-btn primary" disabled={busy || !key.trim()} onclick={() => saveSetup(true)}>Check and save</button>
          </div>
          <p class="amp-help">Use an <b>application</b> key: on AcoustID choose <i>Register an application</i>, name it "AMP Verse", and copy the key it gives you. The key on your AcoustID account page is a different one and won't work here.</p>
          <a class="link" href={setup.registration_url} target="_blank" rel="noreferrer">Register an application (free) ↗</a>
          <label class="check"><input type="checkbox" checked={setup.write_tags} disabled={busy} onchange={e => saveSetup(true, { write_tags: e.currentTarget.checked })} /> Write tags into the files</label>
          <label class="check"><input type="checkbox" checked={setup.organize} disabled={busy} onchange={e => saveSetup(true, { organize: e.currentTarget.checked })} /> Rename and sort files</label>
        {/if}
      {/if}
    </section>

    <section class="panel">
      <h2>What it has learned</h2>
      {#if learning}<p class="amp-help">{learning.corrections} of your corrections are teaching it{learning.outbox ? ` · ${learning.outbox} waiting to send to the server` : ''}.</p>{/if}
      <p class="amp-help">Fix a tempo, key or grid and it learns your library's habits, then rechecks similar songs.</p>
    </section>
  </div>
{/if}

<style>
  .library { grid-column: 1 / -1; min-width: 0; }
  .stage { max-width: 50%; overflow-wrap: anywhere; }
  .grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(320px, 100%), 1fr)); gap: 14px; }
  .panel { background: var(--amp-panel); border-radius: var(--amp-radius-lg); padding: 18px; display: flex; flex-direction: column; gap: 10px; }
  h2 { margin: 0; font-size: 18px; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; }
  .row .amp-field { flex: 1 1 200px; }
  ul { list-style: none; margin: 0; padding: 0; max-height: 280px; overflow: auto; }
  li { display: flex; gap: 10px; padding: 6px 0; border-top: 1px solid var(--amp-line); font-size: 14px; }
  .t { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .stage { color: var(--amp-accent); font-size: 12px; }
  .check { display: flex; align-items: center; gap: 10px; font-size: 14px; }
  .link { color: var(--amp-accent); font-size: 13px; font-weight: 700; }
</style>
