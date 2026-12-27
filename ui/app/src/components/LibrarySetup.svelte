<script lang="ts">
  import PlaybackFolder from '../components/PlaybackFolder.svelte'
  import SpokenReview from '../components/SpokenReview.svelte'
  import { analyseWaiting } from '../lib/analyse'
  // "Set up your library": the four steps Pedro asked for, in order (issue #52).
  // 1 Import (list only)  2 Choose where the library lives  3 Ask to analyse, basic, in the background  4 Offer to sort.
  // Each step waits for the one before. Steps whose engine method isn't there yet say so calmly.
  import { onMount } from 'svelte'
  import { Dialog } from '@amp/kit'
  import { call, listen, EngineError } from '../lib/engine'
  import { inApp } from '@amp/api'
  import { scans } from '../lib/scans.svelte'
  import AddFolderDialog from './AddFolderDialog.svelte'

  interface Stats { songs: number, waiting: number, unanalysed?: number }
  interface Home { path: string | null, free_bytes: number | null }
  interface Progress { job: string, done: number, total: number, current_title?: string, state: 'running' | 'paused' | 'done' | 'failed' | 'cancelled', identified?: number, not_found?: number, sortable?: number }
  interface Move { id: string, from: string, to: string, rename: boolean }
  interface Plan { moves: Move[], conflicts: { id: string, to: string, reason: string }[], unchanged: number, bytes: number }

  let stats = $state<Stats | null>(null)
  let folders: string[] = $state([])
  let home = $state<Home | null>(null)
  let homeMissing = $state(false)
  let job = $state<Progress | null>(null)
  let analyseMissing = $state(false)
  let sortable = $state<number | null>(null)
  let sortMissing = $state(false)
  let plan = $state<Plan | null>(null)
  let planOpen = $state(false)
  let writeTags = $state(true)
  let adding = $state(false)
  let picking = $state(false)
  let note = $state('')
  let hidden = $state(false)

  const notYet = (e: unknown) => e instanceof EngineError && (e.code === 'not_implemented' || e.code === 'bad_params' || e.missing)
  const KEY = 'amp.librarySetup.hidden'
  try { hidden = localStorage.getItem(KEY) === '1' } catch { /* storage off */ }

  const unanalysed = $derived(stats ? (stats.unanalysed ?? stats.waiting) : 0)
  const step = $derived(!stats || !folders.length || !stats.songs ? 1 : !home?.path && !homeMissing ? 2 : job && (job.state === 'running' || job.state === 'paused') ? 3 : unanalysed > 0 && !analyseMissing ? 3 : (sortable ?? 0) > 0 ? 4 : 5)

  async function load() {
    try { stats = await call<Stats>('library', 'stats', {}) } catch { /* Library missing: hub shows that */ }
    try { folders = await call<string[]>('library', 'folders', {}) } catch { folders = [] }
    try { home = await call<Home>('library', 'home', {}); homeMissing = false } catch (e) { if (notYet(e)) homeMissing = true }
  }
  onMount(() => {
    void load()
    const a = listen(['library.changed', 'library.scan'], () => void load())
    const b = listen(['genius.progress'], ev => {
      job = ev.data as Progress
      if (job.state === 'done') { sortable = job.sortable ?? null; void load() }
    })
    return () => { a(); b() }
  })

  async function setHome(path: string) {
    try { home = await call<Home>('library', 'set_home', { path }) ?? { path, free_bytes: null }; if (!home.path) home = { path, free_bytes: null }; note = '' }
    catch (e) { if (notYet(e)) { homeMissing = true; note = 'Choosing where the library lives arrives with the next update.' } else throw e }
  }
  // The phone app doesn't analyse music itself: it asks the AMP Verse PC or server it's connected to.
  const phone = (inApp() && /Android/i.test(navigator.userAgent))
  let needPartner = $state(false)
  async function analyse() {
    note = ''; needPartner = false
    try { const n = await analyseWaiting(); job = { job: 'genius', done: 0, total: n, state: n ? 'running' : 'done' } }
    catch (e) {
      if (phone) needPartner = true
      else if (notYet(e)) { analyseMissing = true; note = 'Asking before analysing arrives with the next update. Until then, Library → Analysis can analyse songs one batch at a time.' }
      else note = (e as Error).message
    }
  }
  async function control(m: 'pause' | 'resume' | 'cancel') {
    if (!job) return
    try { await call('genius', m, { job: job.job }) } catch (e) { note = (e as Error).message }
  }
  async function openPlan() {
    note = ''
    try { plan = await call<Plan>('genius', 'sort_plan', { scope: 'all' }); planOpen = true }
    catch (e) { if (notYet(e)) { sortMissing = true; note = 'Sorting arrives with the next update.' } else note = (e as Error).message }
  }
  async function sort() {
    try { await call('genius', 'sort', { scope: 'all', write_tags: writeTags, copy: false }); planOpen = false; sortable = 0; note = 'Sorting in the background. You can undo it from Library → Analysis.' }
    catch (e) { note = (e as Error).message }
  }
  function hide() { hidden = true; try { localStorage.setItem(KEY, '1') } catch { /* storage off */ } }
  const n = (x: number) => x.toLocaleString()
  const gb = (b: number | null) => b === null ? '' : ` · ${(b / 1e9).toFixed(b > 1e11 ? 0 : 1)} GB free`
  const short = (p: string) => p.length > 48 ? '…' + p.slice(-46) : p
</script>

{#if !hidden && step < 5}
  <section class="setup" data-part="card" aria-label="Set up your library">
    <header>
      <div>
        <div class="amp-label">SET UP YOUR LIBRARY</div>
        <h2>{['', 'Add your music', 'Choose where your library lives', job?.state === 'running' || job?.state === 'paused' ? 'Analysing in the background' : 'Analyse your music?', 'Sort your music?'][step]}</h2>
      </div>
      <button class="amp-btn small ghost" onclick={hide} title="You can do these from Library → Folders and Analysis any time">Hide</button>
    </header>

    <ol class="steps" aria-label="Steps">
      {#each ['Add music', 'Library home', 'Analyse', 'Sort'] as label, i}
        <li class:done={step > i + 1} class:now={step === i + 1}><span class="dot" aria-hidden="true">{step > i + 1 ? '✓' : i + 1}</span>{label}</li>
      {/each}
    </ol>

    {#if step === 1}
      <p>Point AMP Verse at the folders where your music already is. It lists the songs and leaves the files where they are: nothing is analysed, moved or renamed yet.</p>
      <div class="row"><button class="amp-btn primary" onclick={() => (adding = true)}>Add a music folder</button>
        {#if scans.running.length}<span class="muted">Scanning in the background…</span>{/if}</div>

    {:else if step === 2}
      <p><b>{n(stats?.songs ?? 0)} songs</b> listed from {folders.length} folder{folders.length === 1 ? '' : 's'}. Next, choose the folder your library will live in. Sorted music goes there later, only if you say so.</p>
      <div class="row">
        <button class="amp-btn primary" onclick={() => (picking = true)}>Choose a folder…</button>
        {#each folders.slice(0, 2) as f}<button class="amp-btn" onclick={() => setHome(f)} title={f}>Use {short(f)}</button>{/each}
        <button class="amp-btn ghost" onclick={() => (adding = true)}>Add another music folder</button>
      </div>

    {:else if step === 3}
      {#if job && (job.state === 'running' || job.state === 'paused')}
        <p>{job.state === 'paused' ? 'Paused' : 'Working out'} what each song is, its tempo, key and energy. {job.current_title ? `Now: ${job.current_title}.` : ''} You can keep using AMP Verse.</p>
        <div class="progress" role="progressbar" aria-valuenow={job.done} aria-valuemax={job.total} aria-label="Analysis"><span style:width="{job.total ? (job.done / job.total) * 100 : 0}%"></span></div>
        <div class="row"><span class="muted">{n(job.done)} of {n(job.total)}{job.identified ? ` · ${n(job.identified)} identified` : ''}</span>
          {#if job.state === 'running'}<button class="amp-btn small" onclick={() => control('pause')}>Pause</button>{:else}<button class="amp-btn small" onclick={() => control('resume')}>Resume</button>{/if}
          <button class="amp-btn small ghost" onclick={() => control('cancel')}>Stop</button></div>
      {:else}
        {#if phone}
          <p>This phone runs the light version of AMP Verse: it doesn't analyse music itself. Your <b>AMP Verse PC or server</b> analyses these <b>{n(unanalysed)} songs</b>, and this phone gets each one's name, tempo, key and energy when it syncs with it over Wi-Fi.</p>
          <div class="row"><button class="amp-btn primary" onclick={analyse}>Analyse on my PC or server</button><button class="amp-btn ghost" onclick={hide}>Not now</button></div>
          {#if needPartner}<p class="amp-help" role="status">This phone isn't connected to an AMP Verse PC or server yet. With both on the same Wi-Fi, connect one in <a href="#/settings">Settings → Partner servers</a>, then try again. Your songs still play without analysis.</p>{/if}
        {:else}
        <p>Your library lives in <b title={home?.path ?? ''}>{home?.path ? short(home.path) : 'the folder you chose'}</b>{gb(home?.free_bytes ?? null)}. Analyse <b>{n(unanalysed)} songs</b> now? AMP Verse identifies each song and measures tempo, key and energy, in the background. Cues and mix points are left to DJ, which works them out when it needs them.</p>
        <div class="row"><button class="amp-btn primary" onclick={analyse}>Analyse in the background</button><button class="amp-btn ghost" onclick={hide}>Not now</button></div>
        {/if}
      {/if}

    {:else if step === 4}
      <p>Analysis is done. <b>{n(sortable ?? 0)} songs</b> can be sorted into <b title={home?.path ?? ''}>{home?.path ? short(home.path) : 'your library'}</b>, by artist and album. You'll see every move first, and you can undo it.</p>
      <div class="row"><button class="amp-btn primary" onclick={openPlan}>Show what would move</button><button class="amp-btn ghost" onclick={hide}>Not now</button></div>
    {/if}
    {#if phone}<PlaybackFolder />{/if}
    {#if note}<p class="amp-help" role="status">{note}</p>{/if}
  </section>
{/if}

<AddFolderDialog open={adding} onclose={() => (adding = false)} onadded={() => void load()} />
<AddFolderDialog open={picking} onclose={() => (picking = false)} onpick={setHome}
  title="Where should your library live?" label="Library folder" confirm="Use this folder"
  note="Sorted music goes here, in artist and album folders. Nothing moves until you say so. Pick a drive with room to spare." />

<Dialog open={planOpen} title="Sort your music" onclose={() => (planOpen = false)}>
  {#if planOpen}<SpokenReview />{/if}
  {#if plan}
    <p>{n(plan.moves.length)} songs move into your library{plan.conflicts.length ? `, ${n(plan.conflicts.length)} need a look` : ''}, {n(plan.unchanged)} are already in place.</p>
    <ul class="moves">{#each plan.moves.slice(0, 60) as m (m.id)}<li><span class="from" title={m.from}>{short(m.from)}</span><span aria-hidden="true">→</span><span title={m.to}>{short(m.to)}</span></li>{/each}</ul>
    {#if plan.moves.length > 60}<p class="amp-help">…and {n(plan.moves.length - 60)} more.</p>{/if}
    <label class="check"><input type="checkbox" bind:checked={writeTags} /> Also write the corrected names and tags into the files</label>
    <p class="amp-help">Playlists keep working: they follow the songs, not the file paths. You can undo the whole sort from Library → Analysis.</p>
  {/if}
  {#snippet actions()}<button class="amp-btn" onclick={() => (planOpen = false)}>Cancel</button><button class="amp-btn primary" onclick={sort}>Sort {plan ? n(plan.moves.length) : ''} songs</button>{/snippet}
</Dialog>

<style>
  .setup a { color: var(--amp-accent); font-weight: 600; }
  .setup { flex: 1 1 100% !important; margin: 14px 20px 0; padding: 16px 18px; border-radius: var(--amp-radius-lg); background: var(--amp-panel); border: 1px solid var(--amp-border); display: flex; flex-direction: column; gap: 10px; }
  header { display: flex; align-items: flex-start; justify-content: space-between; gap: 10px; }
  h2 { margin: 2px 0 0; font-size: 18px; }
  p { margin: 0; color: var(--amp-text-soft); font-size: 14px; line-height: 1.45; max-width: 760px; }
  .steps { list-style: none; margin: 0; padding: 0; display: flex; gap: 6px 16px; flex-wrap: wrap; font-size: 13px; color: var(--amp-text-dim); }
  .steps li { display: flex; align-items: center; gap: 6px; }
  .steps .now { color: var(--amp-text); font-weight: 700; }
  .steps .done { color: var(--amp-text-soft); }
  .dot { width: 20px; height: 20px; border-radius: 50%; display: grid; place-items: center; font-size: 11px; font-weight: 800; background: var(--amp-raised); }
  .now .dot { background: var(--amp-accent); color: var(--amp-on-accent); }
  .done .dot { background: var(--amp-selected); color: var(--amp-text); }
  .row { display: flex; gap: 8px; flex-wrap: wrap; align-items: center; }
  .muted { color: var(--amp-text-muted); font-size: 13px; }
  .progress { height: 6px; border-radius: 3px; background: var(--amp-raised); overflow: hidden; }
  .progress span { display: block; height: 100%; background: var(--amp-accent); transition: width var(--amp-dur) linear; }
  .moves { list-style: none; margin: 8px 0; padding: 8px 10px; max-height: 240px; overflow: auto; background: var(--amp-field); border-radius: var(--amp-radius); font-size: 12px; }
  .moves li { display: grid; grid-template-columns: 1fr auto 1fr; gap: 8px; padding: 3px 0; }
  .moves span { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .from { color: var(--amp-text-muted); }
  .check { display: flex; gap: 8px; align-items: center; font-size: 14px; margin: 6px 0; }
</style>
