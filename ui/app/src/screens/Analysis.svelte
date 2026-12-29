<script lang="ts">
  import { analyseWaiting } from '../lib/analyse'
  // Genius: what's waiting, song identification setup, and what it has learned.
  import { onMount } from 'svelte'
  import MusicOrganizer from '../components/MusicOrganizer.svelte'
  import { call, listen, EngineError } from '../lib/engine'
  import GeniusBulkEditor from '../components/GeniusBulkEditor.svelte'

  interface Job { id: string, priority: string, stage: string }
  interface Setup { online: boolean, key: string, write_tags: boolean, organize: boolean, registration_url: string, first_run: boolean }
  let available = $state(true)
  let jobs: Job[] = $state.raw([])
  const stages = $derived(new Map(jobs.map(job => [job.id, job.stage])))
  let analysed = $state(0)
  let total = $state(0)
  let refresh = $state(0)
  const percent = $derived(total ? Math.min(100, Math.floor(analysed * 100 / total)) : 0)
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
        const stats = await call<{ waiting?: number, analysed?: number, songs?: number }>('library', 'stats')
        waiting = stats.waiting ?? 0
        analysed = stats.analysed ?? 0
        total = stats.songs ?? 0
      }),
    ])
  }
  onMount(() => {
    void load()
    let timer: ReturnType<typeof setTimeout> | undefined
    const stop = listen(['genius.progress', 'genius.done', 'genius.relearned', 'library.changed'], () => {
      timer ??= setTimeout(() => { timer = undefined; refresh++; void load() }, 3000)
    })
    return () => { clearTimeout(timer); stop() }
  })

  async function act(fn: () => Promise<unknown>, done = '') { busy = true; note = ''; try { await fn(); if (done) note = done; await load() } catch (e) { note = (e as Error).message } finally { busy = false } }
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

<h2 class="title">Genius bulk editor</h2>
<div class="grid">
  <section class="panel library">
    <div class="row">
      <h2>Library analysis</h2>
      <span class="amp-help">{analysed.toLocaleString()} done · {jobs.length.toLocaleString()} working or queued · {waiting.toLocaleString()} waiting</span>
      {#if total}<b>{percent}%</b>{/if}
    </div>
    <progress max={total || 1} value={analysed} aria-label="Library analysis"></progress>
    {#if !available}
      <p class="amp-help">Genius is unavailable. On a phone, connect to your server for analysis.</p>
    {:else}
      {#if note}<p class="amp-help" role="status">{note}</p>{/if}
      <div class="row">
        <button class="amp-btn primary" disabled={busy} onclick={() => act(async () => { const n = await analyzeAll(); note = n ? `Queued ${n} songs.` : 'Everything is already analysed.' })}>Analyse waiting songs</button>
        <button class="amp-btn" disabled={busy} onclick={() => act(() => call('genius', 'undo'), 'Undid the last file change.')}>Undo last file change</button>
      </div>
    {/if}
  </section>
</div>
<GeniusBulkEditor {stages} {refresh} onchanged={load} />
<MusicOrganizer />
{#if available}
  <div class="grid">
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
  .title { font-size: clamp(21px, 3vw, 30px); margin: 0 0 14px; }
  .library b { margin-left: auto; color: var(--amp-accent); }
  progress { width: 100%; height: 9px; accent-color: var(--amp-accent); }
  .grid { margin-bottom: 14px; display: grid; grid-template-columns: repeat(auto-fit, minmax(min(320px, 100%), 1fr)); gap: 14px; }
  .panel { border: 1px solid var(--amp-line); background: var(--amp-panel); border-radius: var(--amp-radius-lg); padding: 18px; display: flex; flex-direction: column; gap: 10px; }
  h2 { margin: 0; font-size: 18px; }
  .row { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .row .amp-field { flex: 1 1 200px; }
  .check { display: flex; align-items: center; gap: 10px; font-size: 14px; }
  .link { color: var(--amp-accent); font-size: 13px; font-weight: 700; }
</style>
