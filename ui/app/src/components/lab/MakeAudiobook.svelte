<script lang="ts">
  // Lab › Make an audiobook (issue 145), shown when Bookshelf is installed: a PDF, EPUB, Word or
  // text file read aloud by a voice on this computer, split into chapters at its headings, and put
  // on the shelf already matched to its text (read along and search work straight away).
  import { hostCommand, inApp } from '@amp/api'
  import { isAndroidApp } from '../../lib/safe-area'
  import { onMount, onDestroy } from 'svelte'
  import { Dialog } from '@amp/kit'
  import Toggle from '../Toggle.svelte'
  import { call, listen, EngineError } from '../../lib/engine'

  interface Voice { id: string, name: string, language: string, gender: string | null, size_mb: number, installed: boolean }
  interface Job { job: string, state: 'queued' | 'running' | 'done' | 'failed' | 'cancelled', done: number, total: number, book?: string, message?: string }

  let open = $state(false)
  let path = $state('')
  let title = $state('')
  let author = $state('')
  let voices: Voice[] = $state([])
  let voice = $state('')
  let speed = $state(1)
  let chapters = $state(true)
  let skipNotes = $state(true)
  let note = $state('')
  let job = $state<Job | null>(null)
  let preview: AudioContext | null = null
  let preparing = $state(false)
  function stopPreview() {
    if (preview) void preview.close()
    preview = null
    preparing = false
  }
  onDestroy(stopPreview)
  async function browse() {
    try {
      const file = await hostCommand<string | null>('pick_source', { folder: false, document: true })
      if (!file) return
      stopPreview()
      note = ''
      path = file
    } catch (e) { note = (e as Error).message || 'Could not open the file picker.' }
  }

  const notYet = (e: unknown) => e instanceof EngineError && (e.code === 'not_implemented' || e.code === 'bad_params' || e.code === 'not_found')
  const SOON = 'Making audiobooks comes with the next Lab update.'

  async function start() {
    open = true; note = ''
    try {
      voices = await call<Voice[]>('lab', 'tts_voices', {})
      if (!voice) voice = voices.find(v => v.installed)?.id ?? voices[0]?.id ?? ''
    } catch (e) { voices = []; note = notYet(e) ? SOON : (e as Error).message }
  }
  let autoTitle = ''
  $effect(() => {
    const p = path.trim(); if (!p || (title && title !== autoTitle)) return
    const base = p.split(/[\\/]/).pop()?.replace(/\.(pdf|epub|docx|txt|md|markdown)$/i, '') ?? ''
    if (base) title = autoTitle = base.replace(/[_]+/g, ' ')
  })
  async function listenTo() {
    stopPreview()
    note = ''
    preparing = true
    let ctx: AudioContext | undefined
    try {
      ctx = preview = new AudioContext()
      await ctx.resume()
      if (preview !== ctx) return
      const { audio } = await call<{ audio: string }>('lab', 'tts_preview', { voice, speed, path: path.trim() || null })
      if (ctx !== preview) return
      const data = Uint8Array.from(atob(audio.slice(audio.indexOf(',') + 1)), c => c.charCodeAt(0))
      const buffer = await ctx.decodeAudioData(data.buffer)
      if (ctx !== preview) return
      const source = ctx.createBufferSource()
      source.buffer = buffer
      source.connect(ctx.destination)
      source.onended = () => { if (preview === ctx) stopPreview() }
      source.start()
    } catch (e) {
      if (ctx && ctx !== preview) return
      stopPreview()
      note = (e as Error).message || 'Could not play this voice.'
    } finally { if (preview === ctx) preparing = false }
  }
  async function make() {
    stopPreview()
    if (!path.trim() || !title.trim() || !voice) return
    note = ''
    try {
      const r = await call<{ job: string, pages?: number, minutes?: number }>('lab', 'make_audiobook', {
        path: path.trim(), title: title.trim(), author: author.trim() || null, voice, speed, chapters_at_headings: chapters, skip_notes: skipNotes,
      })
      job = { job: r.job, state: 'queued', done: 0, total: 1 }
      note = r.minutes ? `About ${Math.round(r.minutes)} minutes of audio. It's made in the background; you can close this.` : 'Made in the background; you can close this.'
    } catch (e) { note = notYet(e) ? SOON : (e as Error).message }
  }
  async function cancel() { if (job) try { await call('lab', 'cancel', { job: job.job }) } catch { /* already over */ } }
  onMount(() => listen(['lab.job'], a => {
    const d = a.data as Job
    if (job && d.job === job.job) job = { ...job, ...d }
  }))
  const pct = $derived(job && job.total ? Math.round((job.done / job.total) * 100) : 0)
</script>

<section class="panel" aria-labelledby="mkbook">
  <header><h2 id="mkbook">Make an audiobook</h2><span class="tag">With Bookshelf</span></header>
  <p class="dim">Turn a PDF, e-book or document into an audiobook read by a voice on this computer. It lands on your Bookshelf with chapters, ready to read along and search.</p>
  {#if job && job.state !== 'done' && job.state !== 'failed' && job.state !== 'cancelled'}
    <div class="prog"><span class="bar"><span style:width="{pct}%"></span></span><span>{job.state === 'queued' ? 'Waiting…' : `${pct}%`}</span>
      <button class="amp-btn small ghost" onclick={cancel}>Stop</button></div>
  {:else if job?.state === 'done'}
    <p class="ok">Done. <a href="#/bookshelf">Open Bookshelf ›</a></p>
  {:else if job?.state === 'failed'}
    <p class="amp-error">{job.message ?? 'It stopped part way.'}</p>
  {/if}
  <button class="amp-btn primary" onclick={start}>Make an audiobook…</button>
</section>

<Dialog {open} title="Make an audiobook" width={480} onclose={() => { stopPreview(); open = false }}>
  <label class="amp-help" for="mk-path">File on this computer or server (PDF, EPUB, DOCX, text or Markdown)</label>
  <div class="row">
    <input id="mk-path" class="amp-field" bind:value={path} placeholder="D:\Books\Training manual.pdf" />
    {#if inApp() && !isAndroidApp()}<button class="amp-btn" onclick={browse}>Browse…</button>{/if}
  </div>
  <label class="amp-help" for="mk-title">Title</label>
  <input id="mk-title" class="amp-field" bind:value={title} />
  <label class="amp-help" for="mk-author">Author (optional)</label>
  <input id="mk-author" class="amp-field" bind:value={author} />
  <label class="amp-help" for="mk-voice">Voice</label>
  <div class="row">
    <select id="mk-voice" class="amp-field" bind:value={voice} disabled={!voices.length}>
      {#each voices as v (v.id)}<option value={v.id}>{v.name} · {v.language}{v.installed ? '' : ` · downloads ${v.size_mb} MB`}</option>
      {:else}<option value="">No voices yet</option>{/each}
    </select>
    <button class="amp-btn" disabled={!voice || preparing} onclick={listenTo}>{preparing ? 'Preparing…' : 'Listen'}</button>
  </div>
  <label class="amp-help" for="mk-speed">Reading speed · {speed.toFixed(2)}×</label>
  <input id="mk-speed" type="range" min="0.75" max="1.5" step="0.05" bind:value={speed} />
  <div class="sw"><span>Start a new chapter at each heading</span><Toggle on={chapters} label="Start a new chapter at each heading" onchange={v => (chapters = v)} /></div>
  <div class="sw"><span>Skip page numbers, headers and footnotes</span><Toggle on={skipNotes} label="Skip page numbers, headers and footnotes" onchange={v => (skipNotes = v)} /></div>
  <p class="amp-help">Scanned PDFs (pictures of pages) need their text read first, which takes longer. Only make audiobooks from files you're allowed to use.</p>
  {#if note}<p class="amp-help" role="status">{note}</p>{/if}
  {#snippet actions()}
    <button class="amp-btn" onclick={() => { stopPreview(); open = false }}>Close</button>
    <button class="amp-btn primary" disabled={!path.trim() || !title.trim() || !voice} onclick={make}>Make it</button>
  {/snippet}
</Dialog>

<style>
  .panel { display: flex; flex-direction: column; gap: 10px; padding: 14px; border-radius: var(--amp-radius-lg); background: var(--amp-panel); border: 1px solid var(--amp-line); min-width: 0; }
  header { display: flex; align-items: center; gap: 10px; }
  h2 { margin: 0; font-size: 15px; flex: 1; }
  .tag { font-size: 11px; font-weight: 700; color: var(--amp-accent); }
  .dim { margin: 0; font-size: 13px; color: var(--amp-text-muted); }
  .row { display: flex; gap: 8px; }
  .row input, .row select { flex: 1; min-width: 0; }
  .prog { display: flex; align-items: center; gap: 10px; font-size: 13px; }
  .bar { flex: 1; height: 6px; border-radius: 3px; background: var(--amp-field); overflow: hidden; }
  .bar span { display: block; height: 100%; background: var(--amp-accent); }
  .ok { margin: 0; font-size: 14px; }
  .ok a { color: var(--amp-accent); }
  .sw { display: flex; align-items: center; justify-content: space-between; gap: 12px; font-size: 14px; }
  input[type=range] { width: 100%; margin: 0; accent-color: var(--amp-accent); }
</style>
