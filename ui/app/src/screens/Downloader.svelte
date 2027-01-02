<script lang="ts">
  import MeBadge from '../components/MeBadge.svelte'
  import '@fontsource/share-tech-mono/400.css'
  import '@fontsource/orbitron/900.css'
  import { DOWNLOADER_THEME, rainColumns } from '../lib/downloader-theme'
  // Downloader, laid out like the "Downloader" mockups. Playlist link: paste or share a playlist link, see
  // which songs you already have, import the playlist and download what's missing. Wanted from Library:
  // versions you picked in a playlist that you don't have yet. Sources are provider add-ons; AMP Verse
  // ships none. Until the engine resolves playlists (issue 103), a link or words are searched on the source.
  import { onMount } from 'svelte'
  import { Chip, Dialog, Icon } from '@amp/kit'
  import GUIDE_MD from '../lib/downloader-sources-guide.md?raw'
  import { hostCommand, inApp } from '@amp/api'
  import { installed } from '../lib/modules.svelte'
  import type { Job } from '@amp/api/downloader'
  import { call, EngineError, listen } from '../lib/engine'
  import { sharedAudioLink, sourceForLink } from '../lib/downloader-link'

  let { sharedLink = $bindable(null) }: { sharedLink?: string | null } = $props()
  import { tileColor } from '../lib/library'

  interface Result { item: string, title?: string, artist?: string }
  // downloader.resolve (issue 103): a playlist from a link, each song matched against the library.
  interface Track { item: string, title: string, artist: string, seconds: number | null, library: { status: 'have' | 'check' | 'missing', id?: string, title?: string } }
  interface Playlist { title: string, provider: string, kind: string, art: string | null, tracks: Track[] }
  // library.wanted (issue 103): versions picked in a playlist that aren't in the library yet.
  interface Wanted { id: string, title: string, artist: string, playlist: string, replaces: string, search: string, step: 'find' | 'download' | 'analyze' | 'import' | 'tag' | 'done', progress: number | null, link: string | null }
  interface Recent { url: string, title: string, missing: number, total: number }

  const FORMATS = [['Original', 'Original'], ['MP3', 'MP3'], ['Opus', 'Opus'], ['FLAC', 'FLAC']] as const
  // The audio stream the source fetches (what comes in), separate from the format the file is saved in.
  // "Best" lets the source pick its highest-quality audio. Sent as `stream` to downloader.download.
  const STREAMS = [['best', 'Best'], ['opus', 'Opus'], ['m4a', 'M4A'], ['mp3', 'MP3']] as const
  const ACTIVE = new Set(['Queued', 'Downloading', 'Converting', 'Canceling'])
  const STEPS: [Wanted['step'], string][] = [['find', 'Find'], ['download', 'Download'], ['analyze', 'Analyze'], ['import', 'Import'], ['tag', 'Name, tag & sort'], ['done', 'In playlist']]
  const RECENT = 'amp.downloader.recent'
  const FORMAT = 'amp.downloader.format'
  const STREAM = 'amp.downloader.stream'

  type Tab = 'link' | 'wanted'
  const manager = $derived(installed.edition === 'server')
  let hits = $state<string[]>([])
  let term = $state('')
  let hitError = $state('')
  let loadingHits = false
  async function loadHits() {
    if (loadingHits) return
    loadingHits = true
    try { hits = await call<string[]>('server','hitlist'); hitError = '' }
    catch (e) { if (manager) hitError = (e as Error).message }
    finally { loadingHits = false }
  }
  async function editHit(op: 'add'|'remove', value: string) {
    try {
      hits = await call<string[]>('server','edit_hitlist',{ op, term: value })
      hitError = ''
      if (op === 'add') term = ''
    } catch (e) { hitError = (e as Error).message }
  }
  let tab: Tab = $state(location.hash === '#/downloader/wanted' ? 'wanted' : 'link')
  type Source = { name: string, audio_streams?: string[], synced?: boolean, removable?: boolean, mobile?: string }
  let sources: Source[] = $state([])
  const providers = $derived(sources.map(s => s.name))
  let provider = $state('')
  let phase: 'loading' | 'ready' | 'error' = $state('loading')
  let input = $state('')
  let looking = $state(false)
  let playlist = $state<Playlist | null>(null)
  let results: Result[] = $state([])
  let searched = $state('')
  let filter: 'all' | 'missing' | 'check' | 'have' = $state('all')
  const savedFormat = read<string>(FORMAT, 'Original')
  let format = $state(savedFormat)
  const outputs = savedFormat === 'M4A' ? [...FORMATS, ['M4A', 'M4A']] : FORMATS
  const source = $derived(sources.find(s => s.name === provider))
  const streams = $derived(STREAMS.filter(([id]) => id === 'best' || !source?.audio_streams || source.audio_streams.includes(id === 'm4a' ? 'aac' : id)))
  let stream = $state(read(STREAM, 'best'))
  const android = inApp() && /Android/i.test(navigator.userAgent)
  type Destination = 'downloads' | 'folder' | 'library' | 'lab'
  const destinations: Record<Destination,string> = {downloads:'Downloads',folder:'Choose folder…',library:'Library',lab:'Lab'}
  let destination = $state<Destination>('downloads')
  let folder = $state('')
  async function chooseDestination(key: Destination) {
    if (key === 'folder') {
      try {
        const picked = android
          ? await hostCommand<string|null>('pick_download_folder', {})
          : await hostCommand<string|null>('pick_folder', {title:'Save downloads to', start:folder || null})
        if (!picked) return
        folder = picked
      } catch { say('Could not open the folder picker.'); return }
    }
    destination = key
  }
  let jobs: Job[] = $state([])
  let delivery = $state<Record<string,string>>({})
  const pending = new Set<string>()
  async function deliver(j:Job, retry=false) {
    const id=j.transfer_id
    if (!id || !inApp() || !j.destination || j.phase !== 'Finished' || !j.files || pending.has(id) || (!retry && delivery[id])) return
    pending.add(id)
    const key = 'amp.delivered.'+id
    let index = Number(read(key,'0'))
    const target = destinations[j.destination as Destination]
    try {
      for (; index<j.files; index++) {
        delivery[id]='Saving '+(index+1)+' of '+j.files+'…'
        const args={job:j.job,index,transferId:id}
        if (android && ['downloads','folder'].includes(j.destination)) {
          await hostCommand('save_download',{...args,folder:j.folder || 'downloads'})
        } else {
          await hostCommand('deliver_download',{...args,destination:j.destination,folder:j.folder || null})
        }
        keep(key,String(index+1))
      }
      delivery[id]=j.destination==='folder' ? 'Saved to selected folder' : 'Sent to '+target
    } catch(e) {
      delivery[id]='Retry — '+(typeof e==='string' ? e : 'Could not deliver the download.')
    } finally { pending.delete(id) }
  }
  // Downloads started from a playlist, by track, kept across reloads so a track isn't downloaded twice.
  const STARTED = 'amp.downloader.started'
  let started: Record<string, number> = $state(read(STARTED, {} as Record<string, number>))
  $effect(() => { keep(STARTED, started) })
  const jobOf = (item: string) => { const id = started[item]; return id == null ? null : jobs.find(j => j.job === id) ?? null }
  // What a track's row says while its download runs and right after.
  function trackState(t: Track): { text: string, tone: 'run' | 'done' | 'fail' } | null {
    if (started[t.item] == null) return null
    const j = jobOf(t.item)
    if (!j) return { text: 'Analysing…', tone: 'done' }   // finished and cleared from the queue
    if (deliveryFailed(j)) return { text: 'Delivery failed', tone: 'fail' }
    if (j.phase === 'Failed' || j.failed > 0) return { text: 'Download failed', tone: 'fail' }
    if (j.phase === 'Finished') return { text: 'Analysing…', tone: 'done' }
    return { text: j.total ? `Downloading ${Math.round((j.done / j.total) * 100)}%` : 'Downloading…', tone: 'run' }
  }
  // When a download finishes, ask the source again so the rows show what's now in the library.
  let refreshed = new Set<number>()
  $effect(() => {
    const finished = jobs.filter(j => j.phase === 'Finished' && Object.values(started).includes(j.job) && !refreshed.has(j.job))
    if (!finished.length || !playlist) return
    for (const j of finished) refreshed.add(j.job)
    setTimeout(() => void refreshPlaylist(), 3000)
  })
  async function refreshPlaylist() {
    const q = input.trim(); if (!playlist || !provider || !isLink(q)) return
    try {
      const token = request
      const next = await call<Playlist>('downloader', 'resolve', { provider: playlist.provider, url: q })
      if (token !== request) return
      // Tracks now in the library don't need their 'started' marker any more.
      const have = new Set(next.tracks.filter(t => t.library.status !== 'missing').map(t => t.item))
      started = Object.fromEntries(Object.entries(started).filter(([item]) => !have.has(item)))
      playlist = next
    } catch { /* keep what's shown */ }
  }
  let retrying = $state(false)
  const deliveryFailed = (j: Job) => j.phase === 'Finished' && delivery[j.transfer_id]?.startsWith('Retry')
  const failed = $derived(jobs.filter(j => j.retryable || deliveryFailed(j)))
  async function retryFailed(job?: Job) {
    if (retrying) return
    retrying = true
    const batch = job ? [job] : failed
    try {
      if (batch.some(j => j.retryable)) {
        await call('downloader', 'retry_failed', job ? { job: job.job } : { all: true })
        await poll()
      }
    } catch (e) { say((e as Error).message || 'Could not restart downloads.') }
    finally {
      for (const j of batch) if (deliveryFailed(j)) await deliver(j, true)
      retrying = false
    }
  }
  let wanted: Wanted[] | null = $state(null)
  let wantedNote = $state('')
  let pasted: Record<string, string> = $state({})
  let recent: Recent[] = $state(read(RECENT, []))
  let note = $state('')
  let copied: string | null = $state(null)

  function read<T>(key: string, fallback: T): T { try { return JSON.parse(localStorage.getItem(key) ?? 'null') ?? fallback } catch { return fallback } }
  function keep(key: string, value: unknown) { try { localStorage.setItem(key, JSON.stringify(value)) } catch { /* private mode */ } }

  let providerVersion = 0
  let refreshing = $state(false)
  let syncMessage = $state('')
  async function refreshSources() {
    if (!android || refreshing) return
    refreshing = true
    syncMessage = ''
    try {
      const reply = await call<{ source_count?: number }>('server', 'sync', { since: 0, refresh_sources: true })
      await load()
      if (reply.source_count === 0) syncMessage = 'No compatible sources. On your server, update Downloader and check mobile support under Manage providers.'
      else if (!sources.some(s => s.synced)) syncMessage = 'No sources synced. Check that Downloader is enabled and up to date on both devices.'
      else syncMessage = 'Sources refreshed. Downloads run on this phone.'
    } catch (e) {
      syncMessage = e instanceof EngineError && e.code === 'denied'
        ? 'Source sync was denied. Check for updates to AMP Verse and Downloader, then check music access in Remote.'
        : e instanceof EngineError ? e.message : 'Could not refresh sources. Check your server connection.'
    } finally { refreshing = false }
  }
  async function load() {
    const version = ++providerVersion
    try {
      const next = await call<(string | Source)[]>('downloader', 'providers', { details: true })
      if (version !== providerVersion) return
      sources = next.map(s => typeof s === 'string' ? { name: s } : s)
      if (!providers.includes(provider)) provider = providers[0] ?? ''
      phase = 'ready'
    } catch { if (version === providerVersion) phase = 'error' }
  }
  // Add source: import one (checked before it's added), or the guide to build one (issue 225).
  const GUIDE_URL = 'https://github.com/gitwide-cloud/amp-verse-v2/blob/main/docs/DOWNLOADER_SOURCES.md'
  let adding: 'menu' | 'import' | 'guide' | null = $state(null)
  let srcPath = $state('')
  let checking = $state(false)
  let picking = $state(false)
  let sourceError = $state('')
  let removing = $state('')
  async function uninstallSource() {
    const name = removing
    if (android || checking || !sources.some(s => s.name === name && s.removable && !s.synced)) return
    checking = true
    sourceError = ''
    const selected = provider === name || playlist?.provider === name
    try {
      await call('downloader', 'remove_source', { name })
      if (selected) changeInput(input)
      removing = ''
      await load()
      say(`${name} uninstalled. Your downloads are still here.`)
    } catch (e) {
      sourceError = (e as Error).message || 'Could not uninstall this source.'
    } finally { checking = false }
  }
  async function browseSource(folder: boolean) {
    if (picking || checking) return
    sourceError = ''
    picking = true
    try {
      const path = await hostCommand<string | null>('pick_source', { folder })
      if (path && adding === 'import') srcPath = path
    } catch (e) {
      sourceError = typeof e === 'string' ? e : 'Could not open the file picker. Try again.'
    } finally { picking = false }
  }
  let review = $state<{ name: string, description: string, hosts: string[], runtime: string, mobile?: string, files: number, size: number, conflict?: boolean, can_replace?: boolean } | null>(null)
  let conflict = $state<'replace' | 'rename' | null>(null)
  let newName = $state('')
  const duplicate = $derived(providers.some(p => p.toLowerCase() === newName.trim().toLowerCase())
    || review?.name.toLowerCase() === newName.trim().toLowerCase())
  const validRename = $derived(/^[a-zA-Z0-9 _-]{1,40}$/.test(newName.trim()) && !duplicate)
  const canAddSource = $derived(!!review && !checking && (!review.conflict
    || (conflict === 'replace' ? review.can_replace === true : conflict === 'rename' && validRename)))
  // On the server's web page there's no file picker for the server's disk, so the ZIP is uploaded from
  // this device in 1 MB pieces (downloader.upload_source, issue 319). The server keeps it in a staging
  // folder and the normal inspection runs on it before anything is added.
  let uploadPct: number | null = $state(null)
  const MAX_ZIP = 50 * 1024 * 1024
  async function uploadZip(file: File | undefined) {
    if (!file) return
    sourceError = ''
    if (!/\.zip$/i.test(file.name)) { sourceError = 'Choose a .zip file.'; return }
    if (file.size > MAX_ZIP) { sourceError = 'That ZIP is over 50 MB. Sources are usually much smaller.'; return }
    const CHUNK = 1024 * 1024
    uploadPct = 0
    try {
      let upload: string | null = null
      let path = ''
      for (let offset = 0; offset < file.size || offset === 0; offset += CHUNK) {
        const buf = new Uint8Array(await file.slice(offset, offset + CHUNK).arrayBuffer())
        let bin = ''; for (let i = 0; i < buf.length; i += 0x8000) bin += String.fromCharCode(...buf.subarray(i, i + 0x8000))
        const done = offset + CHUNK >= file.size
        const r: { upload: string, path?: string } = await call<{ upload: string, path?: string }>('downloader', 'upload_source',
          { name: file.name, size: file.size, offset, data: btoa(bin), done, ...(upload ? { upload } : {}) })
        upload = r.upload; if (r.path) path = r.path
        uploadPct = Math.min(100, Math.round(((offset + buf.length) / file.size) * 100))
        if (done) break
      }
      if (!path) throw new Error('The server didn\'t keep the upload.')
      srcPath = path
      await checkSource()
    } catch (e) {
      sourceError = e instanceof EngineError && ['not_implemented', 'not_found', 'bad_params'].includes(e.code)
        ? 'Uploading arrives with the next server update. For now, copy the ZIP to the server and type its path.'
        : (e as Error).message || 'The upload stopped. Try again.'
    } finally { uploadPct = null }
  }
  async function checkSource() {
    if (checking || picking) return
    conflict = null
    newName = ''
    sourceError = ''
    checking = true
    try { review = await call('downloader', 'inspect_source', { path: srcPath.trim() }) }
    catch (e) { sourceError = (e instanceof EngineError && ['not_implemented', 'not_found', 'bad_params'].includes(e.code) && /method|unknown|implemented/i.test(e.message) ? 'Importing a source from here arrives with the next Downloader update.' : (e as Error).message || 'That isn\'t a source folder or .zip.') }
    checking = false
  }
  async function addSource() {
    if (android || !review || !canAddSource) return
    checking = true
    try {
      const name = conflict === 'rename' ? newName.trim() : review.name
      await call('downloader', 'add_source', { path: srcPath.trim(),
        ...(conflict ? { conflict } : {}), ...(conflict === 'rename' ? { name } : {}) })
      say(`${name} ${conflict === 'replace' ? 'replaced' : 'added'}.`)
      review = null; adding = null; srcPath = ''
      await load()
      if (providers.includes(name)) provider = name
    } catch (e) {
      review = null
      sourceError = (e as Error).message || 'Could not add this source. Check it again.'
    } finally { checking = false }
  }
  async function copyGuide() { try { await navigator.clipboard.writeText(GUIDE_MD); say('Guide copied. Paste it into an AI chat and ask it to write a source for your site.') } catch { say('Couldn\'t copy. Use Save instead.') } }
  function saveGuide() {
    const a = document.createElement('a')
    a.href = URL.createObjectURL(new Blob([GUIDE_MD], { type: 'text/markdown' })); a.download = 'AMP Verse - build a Downloader source.md'
    a.click(); setTimeout(() => URL.revokeObjectURL(a.href), 1000)
  }
  const kb = (n: number) => n >= 1e6 ? `${(n / 1e6).toFixed(1)} MB` : `${Math.max(1, Math.round(n / 1e3))} KB`

  async function poll() { try { jobs = await call<Job[]>('downloader', 'queue'); for (const job of jobs) void deliver(job) } catch { /* keep last */ } }
  async function loadWanted() {
    try { wanted = await call<Wanted[]>('library', 'wanted'); wantedNote = '' }
    catch (e) { wanted = []; wantedNote = notYet(e) ? 'Picking a version you don\'t have yet arrives with the next Library update.' : (e as Error).message }
  }
  onMount(() => {
    void load().then(() => { if (android && phase === 'ready') void refreshSources() })
    if (!manager) poll(); loadWanted(); void loadHits()
    const refreshHits = setInterval(loadHits, 30000)
    const stop = listen(['downloader.providers'], () => void load())
    const t = setInterval(() => { if (!manager) poll() }, 1500)
    return () => { clearInterval(refreshHits); clearInterval(t); stop(); clearTimeout(noteTimer) }
  })
  $effect(() => { keep(FORMAT, format) })
  $effect(() => { keep(STREAM, stream) })

  let noteTimer: ReturnType<typeof setTimeout> | undefined
  function say(t: string) { note = t; clearTimeout(noteTimer); if (!/doesn't have permission/.test(t)) noteTimer = setTimeout(() => (note = ''), 8000) }
  // "This add-on doesn't have permission: playlists.write" means Downloader was installed before it asked
  // for that permission. Offer to switch it on here instead of sending the person to Manage add-ons.
  const PERMISSION_NAMES: Record<string, string> = { 'playlists.write': 'make the playlists you import', 'library.write': 'add songs to your library' }
  const missingPermission = $derived(note.match(/doesn't have permission: ([\w.]+)/)?.[1] ?? null)
  let granting = $state(false)
  async function allowPermission(permission: string) {
    granting = true
    try {
      await call('addons', 'grant', { id: 'downloader', permission, on: true })
      clearTimeout(noteTimer); note = ''
      say('Allowed. Try again.')
    } catch (e) { say((e as Error).message || 'Couldn\'t change that. Open Manage add-ons › Downloader to allow it.') }
    granting = false
  }
  const notYet = (e: unknown) => e instanceof EngineError && ['not_implemented', 'not_found', 'bad_params', 'not_installed'].includes(e.code)
  const isLink = (s: string) => /^https:\/\//i.test(s.trim())

  async function paste(set: (v: string) => void) {
    try { set((await navigator.clipboard.readText()).trim()) } catch { say('Couldn\'t read the clipboard. Paste with Ctrl+V or long-press instead.') }
  }
  let request = 0
  function changeInput(value: string) {
    ++request
    input = value
    looking = false
    results = []
    searched = ''
    playlist = null
    detected = undefined
    filter = 'all'
  }
  $effect(() => {
    if (!sharedLink) return
    tab = 'link'
    changeInput(sharedLink)
    sharedLink = null
  })

  // Resolve the link only after its source is known, even when Paste beats the debounce.
  async function look() {
    const q = input.trim()
    if (!q || !provider || looking) return
    const token = ++request
    looking = true; playlist = null; results = []
    try {
      if (isLink(q)) {
        const source = await sourceForLink(q, providers)
        if (token !== request) return
        detectionFailed = false
        detected = source
        if (!source) return
        provider = source
        try {
          const resolved = await call<Playlist>('downloader', 'resolve', { provider, url: q })
          if (token !== request) return
          playlist = resolved
          { const have = new Set(playlist.tracks.filter(t => t.library.status !== 'missing').map(t => t.item)); started = Object.fromEntries(Object.entries(started).filter(([item]) => !have.has(item))) }
          const missing = playlist.tracks.filter(t => t.library.status === 'missing').length
          recent = [{ url: q, title: playlist.title, missing, total: playlist.tracks.length }, ...recent.filter(r => r.url !== q)].slice(0, 6)
          keep(RECENT, recent)
          return
        } catch (e) { if (!notYet(e)) throw e }
      }
      if (token !== request) return
      const rows = await call<Result[]>('downloader', 'search', { provider, query: q })
      if (token === request) { results = rows; searched = q }
    } catch (error) {
      if (token === request) {
        results = []; searched = ''
        if (isLink(q) && !detected) detectionFailed = true
        else say(error instanceof EngineError ? error.message : 'Could not open that link or search. Check the source and try again.')
      }
    }
    finally { if (token === request) looking = false }
  }
  async function download(item: string, name: string, providerName = playlist?.provider ?? provider, artist?: string) {
    try {
      const supported = sources.find(s => s.name === providerName)?.audio_streams
      const selected = stream !== 'best' && (!supported || supported.includes(stream === 'm4a' ? 'aac' : stream))
      const { job } = await call<{ job: number }>('downloader', 'download', { provider: providerName, item, title: isLink(name) ? undefined : name, artist, ...(inApp() ? { destination, folder: destination === 'folder' ? folder : undefined } : {}), format: format === 'Original' ? null : format, ...(selected ? { stream } : {}) })
      started[item] = job
      poll()
    } catch (e) {
      const m = (e as Error).message
      say(/converter/i.test(m) ? 'This format needs a converter. Choose Original or install the converter.' : m || `Couldn't start downloading ${name}.`)
    }
  }
  async function downloadMissing() {
    for (const t of playlist?.tracks ?? []) if (t.library.status === 'missing' && started[t.item] == null) await download(t.item, t.title, playlist?.provider, t.artist)
  }
  async function importPlaylist() {
    if (!playlist) return
    try { await call('downloader', 'import_playlist', { provider: playlist.provider, url: input.trim() }); say(`“${playlist.title}” is in your playlists. Missing songs fill in as they download.`) }
    catch (e) { say(notYet(e) ? 'Importing playlists arrives with the next Downloader update.' : (e as Error).message) }
  }
  async function same(t: Track) {
    try { await call('library', 'confirm_match', { item: t.item, id: t.library.id }); t.library.status = 'have'; playlist = { ...playlist! } }
    catch (e) { say(notYet(e) ? 'That arrives with the next Library update.' : (e as Error).message) }
  }
  async function cancel(job: number) {
    try { await call('downloader', 'cancel', { job }); poll() } catch { say('Couldn\'t cancel that download.') }
  }
  async function copy(text: string, id: string) {
    try { await navigator.clipboard.writeText(text); copied = id; setTimeout(() => (copied = null), 1500) } catch { say('Couldn\'t copy. Select the text and copy it yourself.') }
  }
  async function wantedDownload(w: Wanted) {
    const link = (pasted[w.id] ?? '').trim()
    if (!isLink(link)) { say('Paste the link you found first.'); return }
    const source = await sourceForLink(link, providers).catch(() => null)
    if (!source) { say('No source handles this link.'); return }
    try { await call('library', 'wanted_link', { id: w.id, provider: source, url: link, format: format === 'Original' ? null : format }); loadWanted() }
    catch (e) { if (notYet(e)) await download(link, w.title, source, w.artist); else say((e as Error).message) }
  }
  async function dropWanted(w: Wanted) {
    try { await call('library', 'wanted_remove', { id: w.id }); loadWanted() } catch (e) { say((e as Error).message) }
  }

  const counts = $derived.by(() => {
    const t = playlist?.tracks ?? []
    return { all: t.length, have: t.filter(x => x.library.status === 'have').length, check: t.filter(x => x.library.status === 'check').length, missing: t.filter(x => x.library.status === 'missing').length }
  })
  const shown = $derived((playlist?.tracks ?? []).filter(t => filter === 'all' || t.library.status === filter))
  const length = (s: number | null) => s == null ? '' : `${Math.floor(s / 60)}:${String(Math.round(s % 60)).padStart(2, '0')}`
  const total = $derived.by(() => { const s = (playlist?.tracks ?? []).reduce((a, t) => a + (t.seconds ?? 0), 0); return s >= 3600 ? `${Math.floor(s / 3600)} h ${Math.round((s % 3600) / 60)} min` : `${Math.round(s / 60)} min` })
  const tone = (p: string) => p === 'Finished' ? 'ok' : p === 'Failed' || p === 'Interrupted' ? 'bad' : 'run'
  const PHASES: Record<string, string> = { Queued: 'Waiting', Downloading: 'Downloading', Converting: 'Converting', Canceling: 'Canceling', Finished: 'Done', Failed: 'Failed', Canceled: 'Canceled', Interrupted: 'Stopped when the app closed' }
  const running = $derived(jobs.filter(j => ACTIVE.has(j.phase)))
  const stepIndex = (w: Wanted) => STEPS.findIndex(([s]) => s === w.step)
  // Issue 360: the source is picked from the pasted link; summary of the queue; finished downloads
  // get Preview and temporary tags that help Genius identify the song.
  const rain = rainColumns()
  let detectionFailed = $state(false)
  let detected: string | null | undefined = $state(undefined)
  $effect(() => {
    const v = input.trim()
    const sources = providers
    detectionFailed = false
    if (!isLink(v) || !sources.length) { detected = undefined; return }
    let live = true
    const t = setTimeout(() => {
      sourceForLink(v, sources)
        .then(source => { if (!live) return; detectionFailed = false; detected = source; if (source) provider = source })
        .catch(() => { if (live && !detected) detectionFailed = true })
    }, 150)
    return () => { live = false; clearTimeout(t) }
  })
  const finished = $derived(jobs.filter(j => j.phase === 'Finished').length)
  const overall = $derived.by(() => {
    if (!jobs.length) return 0
    const part = (j: Job) => j.phase === 'Finished' ? 1 : ACTIVE.has(j.phase) && j.total ? j.done / j.total : 0
    return Math.round((jobs.reduce((n, j) => n + part(j), 0) / jobs.length) * 100)
  })
  const waitingJobs = $derived(jobs.filter(j => j.phase === 'Queued').length)
  let tagsOpen: number | null = $state(null)
  let tagTitle = $state('')
  let tagArtist = $state('')
  let tagNote = $state('')
  async function songFor(j: Job): Promise<string | null> {
    if (!j.title) return null
    const page = await call<{ songs: { id: string, title: string }[] }>('library', 'songs', { query: j.title, offset: 0, limit: 5 }).catch(() => ({ songs: [] }))
    return page.songs[0]?.id ?? null
  }
  async function previewJob(j: Job) {
    const id = await songFor(j)
    if (!id) { say('That song isn\'t in the library yet. It shows up once it\'s saved.'); return }
    try { await call('player', 'set_queue', { ids: [id], start: 0 }); await call('player', 'play', { queue_index: 0 }) } catch (e) { say((e as Error).message) }
  }
  function openTags(j: Job) {
    if (tagsOpen === j.job) { tagsOpen = null; return }
    tagsOpen = j.job; tagNote = ''
    const [a, ...t] = (j.title ?? '').split(' - ')
    tagTitle = j.artist ? j.title : t.length ? t.join(' - ') : (j.title ?? ''); tagArtist = j.artist || (t.length ? a : '')
  }
  async function matchOnGenius(j: Job) {
    const id = await songFor(j)
    if (!id) { tagNote = 'Not in the library yet.'; return }
    try {
      await call('genius', 'set_tags', { id, tags: { title: tagTitle.trim(), artist: tagArtist.trim() } })
      await call('genius', 'analyze', { ids: [id], priority: 'recent' })
      tagNote = 'Sent to Genius. These tags are replaced when it finds the song.'
    } catch (e) { tagNote = (e as Error).message }
  }
</script>

<div class="dl" style={DOWNLOADER_THEME}>
  <div class="rain" aria-hidden="true">{#each rain as col, i}<span style:left="{(i / rain.length) * 100 + 2}%" style:animation-delay="{(i % 5) * -1.7}s">{col}</span>{/each}</div>
  <header class="head">
    <div class="titles">
      <div class="brand"><h1>{manager ? 'Providers' : 'Downloader'}</h1><span class="pix" aria-hidden="true"><i></i><i></i><i></i><i></i><i></i></span>
        <span class="sys">&gt; SYS.ONLINE · {#if manager}HITLIST {hits.length}{:else}QUEUE {finished} OF {jobs.length} DONE{/if}<span class="cur">_</span></span></div>
    </div>
    <MeBadge size={30} />
  </header>

  {#if manager}
    <button class="amp-btn primary" onclick={() => (adding = 'menu')}>Manage providers ({sources.length})</button>
    <p>Upload a provider ZIP here from your desktop. Paired devices receive compatible rules on sync. Downloads run on the device.</p>
  {:else}
  <div class="tabs" role="tablist" aria-label="Downloader">
    <button role="tab" aria-selected={tab === 'link'} class:on={tab === 'link'} onclick={() => (tab = 'link')}><span aria-hidden="true">⛓</span> Playlist link</button>
    <button role="tab" aria-selected={tab === 'wanted'} class:on={tab === 'wanted'} onclick={() => (tab = 'wanted')}><span aria-hidden="true">≡</span> Wanted{#if wanted?.length}<em class="cnt">{wanted.length}</em>{/if}</button>
  </div>

  {/if}
  {#if manager || tab === 'wanted'}
    <section class="panel" aria-label="Server hitlist">
      <h2>Server hitlist · {hits.length}</h2>
      {#if manager}
        <p>Everyone paired with this server can see these requests. Only the search text is shared.</p>
        <form class="wrow" onsubmit={e => { e.preventDefault(); void editHit('add',term) }}>
          <input class="field" aria-label="Song or version" placeholder="Artist, song and version" maxlength="256" bind:value={term} />
          <button class="amp-btn primary" disabled={!term.trim()}>Add request</button>
        </form>
        {#each wanted ?? [] as w (w.id)}
          {#if !hits.includes(w.search)}<div class="wrow"><span class="grow">{w.search}</span><button class="amp-btn small" onclick={() => editHit('add',w.search)}>Publish request</button></div>{/if}
        {/each}
        {#if wantedNote}<p>{wantedNote}</p>{/if}
      {/if}
      {#if hitError}<p role="alert">{hitError}</p>{/if}
      {#each hits as hit}
        <div class="wrow"><span class="grow">{hit}</span>
          {#if manager}<button class="amp-btn small" onclick={() => editHit('remove',hit)}>Remove</button>
          {:else}<button class="amp-btn small" onclick={() => { tab='link'; input=hit; void look() }}>Search</button>{/if}
        </div>
      {:else}<p>No shared requests yet.</p>{/each}
    </section>
  {/if}

  {#if note && missingPermission}
    <div class="note perm" role="status">
      <span>Downloader needs your OK to {PERMISSION_NAMES[missingPermission] ?? missingPermission}.</span>
      <button class="amp-btn small primary" disabled={granting} onclick={() => allowPermission(missingPermission)}>{granting ? 'Allowing…' : 'Allow'}</button>
    </div>
  {:else if note}<p class="note" role="status">{note}</p>{/if}

  {#if phase === 'loading'}<p class="dim">Loading sources…</p>
  {:else if phase === 'error'}<p class="dim">Couldn't reach the Downloader. <button class="link" onclick={load}>Try again</button></p>
  {:else if !manager}
    {#if tab === 'link'}
      <form class="linkrow" onsubmit={e => { e.preventDefault(); look() }}>
        <label class="linkbox" class:has={!!input.trim()}>
          <Icon name="search" size={16} />
          <input value={input} oninput={e => changeInput(e.currentTarget.value)} placeholder={providers.length ? 'Paste a playlist link, or type a song to search' : android ? 'Sync sources first' : 'Add a source first'} aria-label="Playlist link or search" disabled={!providers.length} />
          {#if playlist}<span class="srctag">{playlist.provider} · {playlist.kind}</span>{/if}
        </label>
        <button type="button" class="amp-btn" disabled={!providers.length} onclick={() => paste(v => { changeInput(sharedAudioLink(v) ?? v); look() })}>Paste</button>
        <button class="amp-btn primary" aria-label={looking ? 'Opening' : 'Open'} disabled={!input.trim() || !provider || looking || detected === null}>{looking ? 'Opening…' : '▶ Open'}</button>
      </form>
    {/if}

    <div class="sources">
      <span class="amp-label">Source:</span>
      {#if detectionFailed}<span class="meta bad" role="alert">Couldn’t detect the source. Update Downloader in Manage add-ons, then try again.</span>
      {:else if detected === null}<span class="srcpill none">NONE</span><span class="meta bad">// no source handles this link</span>
      {:else if provider}<span class="srcpill">♪ {provider}{#if detected}<em>AUTO</em>{/if}</span><span class="meta">{detected ? '// detected from the link' : isLink(input) ? '// checking the link…' : '// paste a link and the source is picked for you'}</span>
      {:else}<span class="meta">// no sources yet</span>{/if}
      <span class="grow"></span>
      {#if android}
        {#if source?.synced}<span class="meta">Synced</span>{/if}
        <button type="button" class="addsrc" disabled={refreshing} onclick={refreshSources}>{refreshing ? 'Syncing…' : 'Refresh sources'}</button>
      {:else}
        <button type="button" class="addsrc" onclick={() => (adding = 'menu')}>Manage sources ›</button>
      {/if}
    </div>

    {#if android && syncMessage}<p class="meta" role="status">{syncMessage}</p>{/if}
    <div class="split">
      <div class="main">
        {#if !providers.length}
          <section class="panel empty">
            <b>No download sources yet</b>
            {#if android}
              <span>Refresh sources to get download rules from your paired server. Downloads run on this phone.</span>
              <a class="amp-btn" href="#/remote">Open Remote</a>
            {:else}
              <span>Downloader gets music through sources: small programs you choose and trust. AMP Verse doesn't include any. Import one someone gave you, or build your own with the guide.</span>
              <button type="button" class="amp-btn" onclick={() => (adding = 'menu')}>Add a source</button>
            {/if}
          </section>

        {:else if tab === 'link'}
          {#if playlist}
            {@const p = playlist}
            <section class="panel pl" aria-label="Playlist {p.title}">
              <div class="plhead">
                {#if p.art}<img class="plart" src={p.art} alt="" />{:else}<span class="plart wire" aria-hidden="true"><i></i><i></i><i></i></span>{/if}
                <div class="titles">
                  <span class="pltag">// Playlist from {p.provider}</span>
                  <h2>{p.title}</h2>
                  <span class="plmeta">{counts.all} songs · {total} · {counts.have + counts.check} found · {counts.missing} missing</span>
                </div>
                <div class="placts">
                  <button class="dbtn" onclick={importPlaylist} title="Makes this playlist in AMP Verse with the songs you have. Missing songs fill in as they download.">↓ Import playlist</button>
                  <button class="dbtn go" disabled={!counts.missing} onclick={downloadMissing}>↓ Download {counts.missing} missing</button>
                </div>
              </div>
              <div class="ftabs" role="tablist" aria-label="Show">
                {#each [['all', 'All', counts.all], ['missing', 'Missing', counts.missing], ['check', 'To check', counts.check], ['have', 'In library', counts.have]] as const as [id, name, n]}
                  <button role="tab" aria-selected={filter === id} class:on={filter === id} onclick={() => (filter = id)}>{name} {n}</button>
                {/each}
              </div>
              <ol class="tracks">
                {#each shown as t, i (t.item)}
                  <li class={t.library.status}>
                    <span class="n">{i + 1}</span>
                    <span class="tile" style:background={tileColor(t.item)} aria-hidden="true"></span>
                    <div class="txt"><b>{t.title}</b><span class="meta">{t.artist}</span></div>
                    <span class="len">{length(t.seconds)}</span>
                    <span class="st" title={t.library.status === 'check' ? `You have “${t.library.title ?? 'a version'}”` : undefined}><i aria-hidden="true">●</i> {trackState(t)?.tone === 'done' && t.library.status === 'missing' ? 'Downloaded' : t.library.status === 'have' ? 'In library' : t.library.status === 'check' ? 'To check' : 'Missing'}</span>
                    <span class="acts">
                      {#if trackState(t)}{@const st = trackState(t)!}<span class="meta tstate {st.tone}">{st.text}</span>{#if st.tone === 'fail' && failed.some(j => j.job === started[t.item])}<button class="amp-btn small" disabled={retrying} onclick={() => retryFailed(jobOf(t.item)!)}>Retry</button>{/if}
                      {:else if t.library.status === 'missing'}<button class="rbtn miss" onclick={() => download(t.item, t.title, playlist?.provider, t.artist)}>↓ Download</button>
                      {:else if t.library.status === 'check'}<button class="rbtn ok" onclick={() => same(t)} title="It's the same song as the one you have">Same</button><button class="rbtn chk" onclick={() => download(t.item, t.title, playlist?.provider, t.artist)}>⟳ Get</button>{:else}<span class="dash">—</span>{/if}
                    </span>
                  </li>
                {/each}
              </ol>
            </section>
          {:else if searched && !looking}
            <section class="panel" aria-label="Results">
              {#if results.length}
                <ul class="tracks">
                  {#each results as r (r.item)}
                    <li class="missing">
                      <span class="tile" style:background={tileColor(r.item)} aria-hidden="true"></span>
                      <div class="txt"><b>{r.title || r.item}</b>{#if r.title}<span class="meta">{r.item}</span>{/if}</div>
                      <span class="acts">{#if started[r.item] != null}<span class="meta">In the queue</span>{:else}<button class="amp-btn small get" onclick={() => download(r.item, r.title || r.item, provider, r.artist)} aria-label="Download {r.title || r.item}">Download</button>{/if}</span>
                    </li>
                  {/each}
                </ul>
              {:else}<p class="dim">Nothing found for “{searched}”.</p>{/if}
            </section>
          {:else}
            <section class="panel hint">
              <b>Paste a playlist link to start</b>
              <span>Copy the link from {provider || 'the source'}'s Share button, then press Paste. Or tap Share → AMP Verse on your phone.</span>
            </section>
          {/if}

        {:else}
          <div class="wtitle"><h2>Wanted from your Library</h2><span class="meta">Versions you picked in a playlist that you don't have yet. Copy the search, find it, paste the link.</span></div>
          {#if wantedNote}<p class="dim">{wantedNote}</p>{/if}
          {#if wanted && !wanted.length && !wantedNote}<p class="dim">Nothing wanted right now.</p>{/if}
          {#each wanted ?? [] as w (w.id)}
            {@const at = stepIndex(w)}
            <section class="panel want" class:done={w.step === 'done'} aria-label="Wanted: {w.title}">
              <div class="whead">
                <span class="tile" style:background={tileColor(w.id)} aria-hidden="true"></span>
                <div class="titles"><b><span class="wt">{w.title}</span> · <span class="meta big">{w.artist}</span></b><span class="meta">For {w.playlist} · replaces {w.replaces}</span></div>
                <button class="x" aria-label="Stop wanting {w.title}" onclick={() => dropWanted(w)}><Icon name="close" size={14} /></button>
              </div>
              {#if w.step === 'find'}
                <div class="wrow"><code>{w.search}</code><button class="amp-btn small" onclick={() => copy(w.search, w.id)}>{copied === w.id ? 'Copied' : 'Copy'}</button></div>
                <div class="wrow">
                  <input class="field" bind:value={pasted[w.id]} placeholder="Paste the link you found" aria-label="Link for {w.title}" />
                  <button class="amp-btn small" onclick={() => paste(v => (pasted[w.id] = v))}>Paste</button>
                  <button class="amp-btn small get" onclick={() => wantedDownload(w)}>Download</button>
                </div>
              {:else if w.step !== 'done'}
                <div class="wrow"><span class="meta grow">{w.link ?? ''}</span><span class="bar"><span style:width="{(w.progress ?? 0) * 100}%"></span></span><span class="meta">{STEPS[at][1]}{w.progress != null ? ` · ${Math.round(w.progress * 100)}%` : ''}</span></div>
              {/if}
              <div class="steps">
                {#each STEPS as [s, label], i}<span class="step" class:ok={i < at || w.step === 'done'} class:now={i === at && w.step !== 'done'}>{i < at || w.step === 'done' ? '✓ ' : ''}{label}</span>{/each}
              </div>
            </section>
          {/each}
        {/if}
      </div>

      <aside class="side">
        <section class="panel" aria-labelledby="dls">
          <h2 id="dls">&gt; Downloads</h2>
          <div class="kv"><span title="The audio the source fetches. The saved file can still be another format.">Stream</span><span class="fmts" role="group" aria-label="Audio stream to fetch">{#each streams as [id, name]}<Chip selected={stream === id || (id === 'best' && !streams.some(([value]) => value === stream))} onclick={() => (stream = id)}>{name}</Chip>{/each}</span></div>
          <div class="kv"><span title="The file type saved to your library.">Save as</span><span class="fmts">{#each outputs as [id, name]}<Chip selected={format === id} onclick={() => (format = id)}>{name}</Chip>{/each}</span></div>
          {#if inApp()}
            <div class="kv"><span>Save to</span><span class="fmts">
              {#each Object.keys(destinations).filter(k => k !== 'lab' || installed.engines.has('lab')) as key}
                <Chip selected={destination === key} onclick={() => chooseDestination(key as Destination)}>{destinations[key as Destination]}</Chip>
              {/each}
            </span></div>
            {#if destination === 'folder'}<p class="fine">{android ? 'Selected folder' : folder}</p>
            {:else if destination === 'library'}<p class="fine">{android ? 'Waits in Library until the server can analyze, tag and organize it.' : 'Import into Library for analysis and organization.'}</p>
            {:else if destination === 'lab'}<p class="fine">Open in Lab for editing. Import into Library later if you choose.</p>{/if}
          {:else}<div class="kv"><span>Save to</span><span>Server downloads</span></div>{/if}
          <div class="kv"><span>Gets songs with</span><span>{provider || 'No source yet'}</span></div>
        </section>

        <section class="panel" aria-labelledby="q">
          <div class="qhead"><h2 id="q">&gt; Queue</h2>{#if failed.length}<button class="amp-btn small" disabled={retrying} onclick={() => retryFailed()}>Retry all failed ({failed.length})</button>{/if}<span class="meta">{jobs.length ? `${finished} of ${jobs.length}` : ''}</span></div>
          {#if jobs.length}
            <ul class="queue">
              {#each [...jobs].reverse() as j (j.job)}
                <li class:done={j.phase === 'Finished'}>
                  <div class="txt"><b>{j.title && !/https?:\/\//i.test(j.title) ? j.title : 'Download ' + j.job}</b>
                    <span class="meta">{[j.artist, j.provider === 'youtube' ? 'YouTube' : j.provider].filter(Boolean).join(' · ')}</span>
                    <span class="meta {tone(j.phase)}">{PHASES[j.phase] ?? j.phase}{j.total > 1 ? ' · ' + j.done + ' of ' + j.total : ''}</span>
                    {#if j.phase === 'Failed' && j.detail}<span class="meta fail">{j.detail}</span>{/if}
                    {#if j.source_url}<details class="meta"><summary>Source</summary>{j.source_url}</details>{/if}
                    {#if j.transfer_id && delivery[j.transfer_id]}
                      {#if delivery[j.transfer_id].startsWith('Retry')}<button class="amp-btn small" disabled={retrying} onclick={() => retryFailed(j)}>{delivery[j.transfer_id]}</button>
                      {:else}<span class="meta">{delivery[j.transfer_id]}</span>{/if}
                    {/if}
                    {#if ACTIVE.has(j.phase)}<span class="bar"><span style:width="{j.total ? (j.done / j.total) * 100 : 8}%"></span></span>{/if}</div>
                  {#if ACTIVE.has(j.phase) && j.phase !== 'Canceling'}<button class="amp-btn small" onclick={() => cancel(j.job)}>Cancel</button>{/if}
                  {#if j.retryable}<button class="amp-btn small" disabled={retrying} onclick={() => retryFailed(j)}>Retry</button>{/if}
                  {#if j.phase === 'Finished'}
                    <span class="fin"><button class="sq" aria-label="Preview {j.title ?? 'download'}" onclick={() => previewJob(j)}>▶</button>
                      <button class="tg" aria-expanded={tagsOpen === j.job} onclick={() => openTags(j)}>Tags</button></span>
                  {/if}
                </li>
                {#if tagsOpen === j.job}
                  <li class="tags">
                    <span class="thead"><Icon name="genius" size={16} /> // Temp tags · for Genius</span>
                    <label>Title<input bind:value={tagTitle} /></label>
                    <label>Artist<input bind:value={tagArtist} /></label>
                    <span class="trow"><span class="meta">Replaced by Genius once matched.</span>
                      <button class="amp-btn small primary" onclick={() => matchOnGenius(j)}><Icon name="genius" size={14} /> Match on Genius</button></span>
                    {#if tagNote}<span class="meta" role="status">{tagNote}</span>{/if}
                  </li>
                {/if}
              {/each}
            </ul>
          {:else}<p class="dim">Nothing downloaded yet.</p>{/if}
          {#if jobs.length}
            <div class="summary"><span>{finished} of {jobs.length} done</span><span>{overall}% overall</span>
              <span class="sbar" aria-hidden="true"><span style:width="{overall}%"></span></span>
              <span class="meta">{running.length} running · {waitingJobs} waiting</span></div>
          {/if}
        </section>

        {#if recent.length && false}
          <section class="panel" aria-labelledby="rl">
            <span class="amp-label" id="rl">Recent links</span>
            <ul class="recent">
              {#each recent as r (r.url)}
                <li><button class="link plain" onclick={() => { tab = 'link'; changeInput(r.url); look() }}>{r.title}</button><span class={r.missing ? 'badt' : 'okt'}>{r.missing ? `${r.missing} still missing` : `all ${r.total}`}</span></li>
              {/each}
            </ul>
          </section>
        {/if}
      </aside>
    </div>
  {/if}
</div>

{#if !android}
<Dialog open={adding === 'menu' && !removing} title={manager ? "Manage providers" : "Manage sources"} onclose={() => (adding = null)} width={520}>
  {#each sources as s (s.name)}
    <div class="installed-source">
      <div><strong>{s.name}</strong>{#if s.mobile}<div class="amp-help">Mobile · {s.mobile}</div>{/if}</div>
      {#if s.removable && !s.synced}
        <button class="amp-btn small" aria-label="Uninstall {s.name}" onclick={() => { sourceError = ''; removing = s.name }}>Uninstall…</button>
      {:else}
        <span class="amp-help">{s.synced ? 'Synced' : 'Managed externally'}</span>
      {/if}
    </div>
  {/each}
  <div class="choices">
    <button type="button" class="choice" onclick={() => { srcPath = ''; sourceError = ''; adding = 'import' }}>
      <b>Import a source…</b><span>A source folder or .zip someone gave you. You'll see what it is before it's added.</span></button>
    <button type="button" class="choice" onclick={() => (adding = 'guide')}>
      <b>Build your own</b><span>The guide to write one, by hand or with an AI. Copy it, save it as a .md file, or open it on GitHub.</span></button>
  </div>
  {#snippet actions()}<button class="amp-btn" onclick={() => (adding = null)}>Close</button>{/snippet}
</Dialog>

<Dialog open={!!removing} title="Uninstall {removing}?" onclose={() => { if (!checking) removing = '' }}>
  <p>This removes the source from this installation. Your downloaded files and playlists stay where they are.</p>
  {#if sourceError}<p role="alert">{sourceError}</p>{/if}
  {#snippet actions()}
    <button class="amp-btn" disabled={checking} onclick={() => (removing = '')}>Cancel</button>
    <button class="amp-btn danger" disabled={checking} onclick={uninstallSource}>{checking ? 'Uninstalling…' : 'Uninstall source'}</button>
  {/snippet}
</Dialog>

<Dialog open={adding === 'import' && !review} title="Import a source" onclose={() => (adding = null)} width={520}>
  {#if inApp()}
    <button class="choice" disabled={picking || checking} onclick={() => browseSource(false)}>Browse for ZIP…</button>
    <button class="choice" disabled={picking || checking} onclick={() => browseSource(true)}>Choose source folder…</button>
    <p aria-live="polite">{srcPath.split(/[\\/]/).pop() || 'No source selected'}</p>
  {:else}
    <label class="choice upload" aria-disabled={uploadPct !== null || checking}>
      <b>{uploadPct !== null ? `Uploading… ${uploadPct}%` : 'Upload a ZIP from this device…'}</b>
      <span>Send the source's .zip to the server. It's checked before anything is added.</span>
      <input type="file" accept=".zip,application/zip" disabled={uploadPct !== null || checking}
        onchange={e => { const f = e.currentTarget.files?.[0]; e.currentTarget.value = ''; void uploadZip(f) }} />
    </label>
    <p class="or">or type the path to a source folder or ZIP that's already on the server</p>
    <input class="amp-field srcpath" bind:value={srcPath} aria-label="Path to the source folder or .zip"
      onkeydown={e => e.key === 'Enter' && !checking && srcPath.trim() && checkSource()} />
  {/if}
  {#if sourceError}<p role="alert">{sourceError}</p>{/if}
  <p class="fine">A source is a program. It runs with your permissions on this computer. Add sources only from people you trust, or read the code first.</p>
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (adding = 'menu')}>Back</button>
    <button class="amp-btn primary" disabled={!srcPath.trim() || picking || checking} onclick={checkSource}>{checking ? 'Checking…' : 'Check source'}</button>
  {/snippet}
</Dialog>

<Dialog open={!!review} title={review?.conflict ? `${review.name} already exists` : review ? `Add ${review.name}?` : ''} onclose={() => { if (!checking) review = null }} width={520}>
  {#if review}
    {@const r = review}
    {#if r.description}<p>{r.description}</p>{/if}
    <dl class="facts">
      <dt>Sites</dt><dd>{r.hosts.includes('*') ? 'Any link' : r.hosts.join(', ')}</dd>
      {#if r.mobile}<dt>Mobile</dt><dd>{r.mobile}</dd>{/if}
      <dt>Runs as</dt>
      {#if r.runtime === 'direct'}
        <dd>Direct audio · Downloader handles the transfer</dd>
      {:else}
        <dd>{r.runtime === 'python' ? "A Python script, with AMP Verse's own Python" : 'A program on this computer'}</dd>
      {/if}
      <dt>Size</dt><dd>{r.files} {r.files === 1 ? 'file' : 'files'} · {kb(r.size)}</dd>
    </dl>
    {#if r.runtime === 'direct'}
      <p>Downloader can fetch audio from the sites listed above. This source contains no program.</p>
    {:else}
      <p class="fine">It can do anything you can on this computer. Only add it if you trust where it came from.</p>
    {/if}
    {#if r.conflict}
      <fieldset disabled={checking} class="conflict">
        <legend>Choose how to import this source</legend>
        {#if r.can_replace}
          <label><input type="radio" bind:group={conflict} value="replace" /> Replace the installed source</label>
          {#if conflict === 'replace'}<p role="status">This will overwrite the installed copy of {r.name} with the source shown above.</p>{/if}
        {:else}
          <p>This installation can’t replace {r.name}. Give the new copy a different name.</p>
        {/if}
        <label><input type="radio" bind:group={conflict} value="rename" /> Rename the new source and keep both</label>
        {#if conflict === 'rename'}
          <label>New source name<input class="amp-field" maxlength="40" bind:value={newName} /></label>
          <span class="amp-help" role="status">{duplicate ? 'This name is already in use.' : 'Use 1–40 letters, numbers, spaces, hyphens or underscores.'}</span>
        {/if}
      </fieldset>
    {/if}
  {/if}
  {#snippet actions()}
    <button class="amp-btn" disabled={checking} onclick={() => (review = null)}>Cancel</button>
    <button class="amp-btn primary" disabled={!canAddSource} onclick={addSource}>{checking ? 'Saving…' : conflict === 'replace' ? 'Confirm replacement' : conflict === 'rename' ? 'Add renamed source' : 'Add source'}</button>
  {/snippet}
</Dialog>

<Dialog open={adding === 'guide'} title="Build a Downloader source" onclose={() => (adding = null)} width={640}>
  <p>A source is a small program: Downloader sends it one request as JSON and reads one JSON answer. The guide has the whole contract and a working example. Paste it into Claude, Gemini or another AI and ask it to write a source for your site.</p>
  <p class="fine">Only for music you have the right to download. Sources must not remove DRM or get around a site's paywall or limits.</p>
  <pre class="guide" tabindex="0" aria-label="The guide">{GUIDE_MD}</pre>
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (adding = 'menu')}>Back</button>
    <a class="amp-btn" href={GUIDE_URL} target="_blank" rel="noreferrer noopener">Open on GitHub</a>
    <button class="amp-btn" onclick={saveGuide}>Save .md</button>
    <button class="amp-btn primary" onclick={copyGuide}>Copy guide</button>
  {/snippet}
</Dialog>
{/if}

<style>
  .installed-source { display: flex; align-items: center; justify-content: space-between; gap: 8px; overflow-wrap: anywhere; }
  .conflict { display: grid; gap: 10px; min-width: 0; border: 1px solid var(--amp-border); border-radius: 8px; padding: 12px; }
  .conflict .amp-field { width: 100%; margin-top: 6px; }
  /* Issue 360 Downloader mockup: body. */
  .plart.wire { position: relative; width: 96px; height: 96px; border: 1px solid var(--dl-green, var(--amp-ok)); background: color-mix(in srgb, var(--amp-deck-b) 10%, transparent); display: block; box-shadow: inset 0 0 18px color-mix(in srgb, var(--amp-deck-b) 30%, transparent); }
  .plart.wire i { position: absolute; top: 0; bottom: 0; width: 1px; background: color-mix(in srgb, var(--amp-deck-b) 60%, transparent); }
  .plart.wire i:nth-child(1) { left: 33%; } .plart.wire i:nth-child(2) { left: 50%; } .plart.wire i:nth-child(3) { left: 66%; }
  .pltag { font-family: var(--dl-mono, ui-monospace, monospace); font-size: 11px; letter-spacing: 1px; text-transform: uppercase; color: var(--dl-green, var(--amp-ok)); }
  .plmeta { font-family: var(--dl-mono, ui-monospace, monospace); font-size: 12px; letter-spacing: .5px; text-transform: uppercase; color: var(--amp-text-soft); }
  .placts { display: flex; flex-direction: column; gap: 8px; min-width: 220px; }
  .dbtn { height: 36px; border-radius: 6px; border: 1px solid var(--amp-deck-b); background: transparent; color: var(--amp-deck-b); font-family: var(--dl-mono, ui-monospace, monospace); font-size: 12px; letter-spacing: 1px; text-transform: uppercase; cursor: pointer; }
  .dbtn.go { border: 0; height: 40px; background: var(--dl-green, var(--amp-ok)); color: var(--amp-on-accent); font-weight: 800; }
  .dbtn:disabled { opacity: .5; cursor: default; }
  .ftabs { display: flex; gap: 0; border-bottom: 1px solid color-mix(in srgb, var(--dl-green, var(--amp-ok)) 25%, transparent); margin-top: 6px; }
  .ftabs button { height: 32px; padding: 0 12px; border: 0; border-bottom: 2px solid transparent; background: transparent; color: var(--amp-text-soft); font-family: var(--dl-mono, ui-monospace, monospace); font-size: 12px; text-transform: uppercase; letter-spacing: .5px; cursor: pointer; }
  .ftabs button.on { color: var(--dl-green, var(--amp-ok)); border-bottom-color: currentColor; }
  .tracks { border: 1px solid color-mix(in srgb, var(--dl-green, var(--amp-ok)) 20%, transparent); border-radius: 8px; overflow: hidden; }
  .tracks li { background: transparent !important; border-left: 0 !important; border-radius: 0 !important; border-bottom: 1px solid color-mix(in srgb, var(--dl-green, var(--amp-ok)) 12%, transparent); }
  .tracks li b { color: var(--amp-text) !important; }
  .st { font-family: var(--dl-mono, ui-monospace, monospace); font-size: 11px; text-transform: uppercase; letter-spacing: .5px; color: var(--amp-text-soft); }
  .st i { font-style: normal; }
  .have .st i, .have .st { color: var(--dl-green, var(--amp-ok)); }
  .missing .st i, .missing .st { color: var(--amp-danger); }
  .check .st i, .check .st { color: var(--amp-warn); }
  .rbtn { height: 28px; padding: 0 12px; border-radius: 5px; background: transparent; font-family: var(--dl-mono, ui-monospace, monospace); font-size: 11px; text-transform: uppercase; letter-spacing: .5px; cursor: pointer; }
  .rbtn.miss { border: 1px solid var(--amp-danger); color: var(--amp-danger); }
  .rbtn.chk { border: 1px solid var(--amp-warn); color: var(--amp-warn); }
  .rbtn.ok { border: 1px solid var(--dl-green, var(--amp-ok)); color: var(--dl-green, var(--amp-ok)); }
  .dash { color: var(--amp-text-3); padding: 0 24px; }
  .side { border-left: 1px solid color-mix(in srgb, var(--dl-green, var(--amp-ok)) 25%, transparent); padding-left: 14px; }
  .side > .panel { background: transparent !important; border: 0 !important; padding: 4px 0 !important; }
  .queue li:not(.tags) { border: 1px solid color-mix(in srgb, var(--dl-green, var(--amp-ok)) 30%, transparent); border-radius: 8px; padding: 8px 10px; margin-bottom: 8px; }
  .queue li.tags { border: 1px solid color-mix(in srgb, var(--dl-green, var(--amp-ok)) 30%, transparent); border-top: 0; border-radius: 0 0 8px 8px; margin: -9px 0 8px; padding: 8px 10px; }
  .qhead h2 { font-family: var(--dl-mono, ui-monospace, monospace); text-transform: uppercase; letter-spacing: 1px; font-size: 14px; color: var(--dl-green, var(--amp-ok)); }
  /* Issue 360 Downloader mockup, second pass: smaller title line, underline mono tabs, segmented options in a side column. */
  .head { align-items: center; }
  .tabs { gap: 0 !important; border-bottom: 1px solid color-mix(in srgb, var(--dl-green, var(--amp-ok)) 25%, transparent); }
  .tabs button { border: 0 !important; border-radius: 0 !important; background: transparent !important; border-bottom: 2px solid transparent !important; height: 34px; padding: 0 14px !important; font-size: 12px !important; }
  .tabs button.on { border-bottom-color: currentColor !important; color: var(--dl-green, var(--amp-ok)) !important; }
  .tabs button { color: var(--amp-text-soft) !important; }
  .cnt { font-style: normal; margin-left: 6px; padding: 0 5px; border: 1px solid currentColor; border-radius: 4px; font-size: 11px; }
  .side h2 { font-family: var(--dl-mono, ui-monospace, monospace); text-transform: uppercase; letter-spacing: 1px; font-size: 14px !important; }
  .fmts { display: inline-flex !important; flex-wrap: nowrap !important; gap: 0 !important; border: 1px solid currentColor; border-radius: 6px; overflow: hidden; }
  .fmts :global(button) { border-radius: 0 !important; border: 0 !important; height: 28px !important; padding: 0 10px !important; text-transform: uppercase; font-size: 11px !important; letter-spacing: .5px; }
  .kv { text-transform: uppercase; font-size: 11px; letter-spacing: .5px; }
  .choices { display: flex; flex-direction: column; gap: 8px; }
  .choice { display: flex; flex-direction: column; gap: 3px; padding: 12px 14px; text-align: left; border-radius: var(--amp-radius); border: 1px solid var(--amp-border); background: var(--amp-raised); color: var(--amp-text); font: inherit; cursor: pointer; }
  .choice:hover { border-color: var(--amp-accent); }
  .choice span { color: var(--amp-text-dim); font-size: 13px; }
  .srcpath { width: 100%; box-sizing: border-box; }
  .fine { font-size: 12px; color: var(--amp-text-dim); }
  .facts { display: grid; grid-template-columns: auto 1fr; gap: 4px 12px; margin: 0; }
  .facts dt { color: var(--amp-text-dim); }
  .facts dd { margin: 0; }
  .guide { max-height: 40vh; overflow: auto; white-space: pre-wrap; font: 12px/1.5 var(--amp-mono, ui-monospace, monospace); background: var(--amp-field); padding: 12px; border-radius: var(--amp-radius); }
  .dl { flex: 1 1 100%; box-sizing: border-box; display: flex; flex-direction: column; gap: 16px; padding: 24px 24px 32px; min-width: 0; position: relative; isolation: isolate; color: var(--amp-text);
    background: linear-gradient(var(--amp-line) 1px, transparent 1px) 0 0 / 44px 44px, linear-gradient(90deg, var(--amp-line) 1px, transparent 1px) 0 0 / 44px 44px, var(--amp-bg); }
  .dl > :not(.rain) { position: relative; z-index: 1; }
  .rain { position: absolute; inset: 0; overflow: hidden; pointer-events: none; z-index: 0; }
  .rain span { position: absolute; top: -40%; writing-mode: vertical-rl; font: 14px/1.1 var(--dl-mono); letter-spacing: 4px; color: var(--amp-accent); opacity: .07; animation: rain 14s linear infinite; }
  @keyframes rain { to { transform: translateY(140%) } }
  @media (prefers-reduced-motion: reduce) { .rain span { animation: none; top: 0; } }
  .brand { display: flex; align-items: flex-start; gap: 10px; flex-wrap: wrap; }
  .dl h1 { font: 900 40px/1 Orbitron, var(--dl-mono); letter-spacing: 3px; text-transform: uppercase; background: var(--dl-title); -webkit-background-clip: text; background-clip: text; color: transparent; filter: var(--dl-glow); }
  @media (max-width: 720px) { .dl h1 { font-size: 28px; letter-spacing: 1.5px; } .sys { font-size: 11px; } }
  .pix { display: grid; grid-template-columns: repeat(3, 5px); gap: 3px; margin-top: 2px; }
  .pix i { width: 5px; height: 5px; background: var(--amp-accent); box-shadow: 0 0 6px var(--amp-accent); }
  .pix i:nth-child(2) { grid-column: 3; } .pix i:nth-child(4) { opacity: .5; } .pix i:nth-child(5) { grid-column: 2; opacity: .3; }
  .sys { align-self: center; font: 14px var(--dl-mono); letter-spacing: 1.5px; color: var(--dl-cyan); }
  .cur { animation: blink 1s steps(1) infinite; }
  @keyframes blink { 50% { opacity: 0 } }
  .dl :global(.amp-btn), .dl .tabs button, .dl .amp-label, .dl :global(.chip) { font-family: var(--dl-mono); text-transform: uppercase; letter-spacing: 1px; }
  .srcpill { display: inline-flex; align-items: center; gap: 6px; padding: 3px 10px; border: 1px solid var(--amp-accent); border-radius: 6px; font: 13px var(--dl-mono); color: var(--amp-accent); text-transform: uppercase; }
  .srcpill em { font-style: normal; font-size: 10px; padding: 0 5px; border-radius: 3px; background: var(--amp-accent); color: var(--amp-on-accent); }
  .srcpill.none { border-color: var(--amp-danger); color: var(--amp-danger); }
  .meta.bad { color: var(--amp-danger); }
  .sources .grow { flex: 1; }
  .sources .meta, .sys, .dl .fine { font-family: var(--dl-mono); }
  .fin { display: inline-flex; gap: 6px; }
  .sq { width: 32px; height: 32px; border-radius: 6px; border: 1px solid var(--amp-accent); background: none; color: var(--amp-accent); cursor: pointer; }
  .tg { height: 32px; padding: 0 10px; border-radius: 6px; border: 1px solid var(--dl-cyan); background: color-mix(in srgb, var(--dl-cyan) 12%, transparent); color: var(--dl-cyan); font: 12px var(--dl-mono); text-transform: uppercase; cursor: pointer; }
  .queue li.tags { flex-direction: column; align-items: stretch; gap: 8px; border: 1px solid color-mix(in srgb, var(--dl-cyan) 45%, transparent); font: 12px var(--dl-mono); }
  .thead { display: flex; align-items: center; gap: 6px; color: var(--dl-cyan); }
  .tags label { display: grid; grid-template-columns: 54px 1fr; align-items: center; gap: 8px; color: var(--amp-text-soft); text-transform: uppercase; }
  .tags input { height: 30px; padding: 0 8px; border-radius: 5px; border: 1px solid var(--amp-border); background: var(--amp-field); color: var(--amp-text); font: 13px var(--dl-mono); }
  .trow { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  .summary { display: grid; grid-template-columns: 1fr auto; gap: 6px; margin-top: 10px; padding: 10px 12px; border: 1px solid var(--amp-border); border-radius: 8px; font: 13px var(--dl-mono); text-transform: uppercase; }
  .sbar { grid-column: 1 / -1; height: 6px; border-radius: 3px; background: var(--amp-raised); overflow: hidden; }
  .sbar span { display: block; height: 100%; background: var(--dl-bar); }
  .summary .meta { grid-column: 1 / -1; }
  @media (max-width: 720px) { .dl { padding: 12px 12px 24px; } }
  h1 { margin: 0; font: 800 40px/1.1 var(--amp-font); }
  .sub { margin: 6px 0 0; color: var(--amp-text-muted); font-size: 14px; }
  h2 { margin: 0; font: 700 18px var(--amp-font-display); }
  .tabs { display: flex; gap: 8px; flex-wrap: wrap; }
  .tabs button { font: 700 14px var(--amp-font); height: 38px; padding: 0 16px; border-radius: var(--amp-radius-pill); border: 1px solid var(--amp-border); background: transparent; color: var(--amp-text-soft); cursor: pointer; }
  .tabs button.on { background: var(--amp-text); border-color: var(--amp-text); color: var(--amp-bg); }
  .panel { display: flex; flex-direction: column; gap: 12px; padding: 16px; border-radius: var(--amp-radius-lg); background: var(--amp-panel); border: 1px solid var(--amp-line); min-width: 0; }
  .titles { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 3px; }
  .meta { font-size: 12px; color: var(--amp-text-muted); }
  .meta.big { font-size: 15px; }
  .linkrow { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; margin: 0; }
  .linkbox { flex: 1 1 360px; display: flex; align-items: center; gap: 10px; height: 50px; padding: 0 14px; border-radius: var(--amp-radius-md); border: 1px solid var(--amp-border); background: var(--amp-panel); color: var(--amp-accent); }
  .linkbox.has { border-color: color-mix(in srgb, var(--amp-accent) 55%, transparent); }
  .linkbox input { flex: 1; min-width: 0; border: 0; background: none; color: var(--amp-text); font: 15px var(--amp-font); outline: none; }
  .srctag { flex: none; padding: 3px 8px; border-radius: var(--amp-radius-pill); background: color-mix(in srgb, var(--amp-danger) 16%, transparent); color: var(--amp-danger-soft); font: 700 11px var(--amp-font); }
  .sources { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .addsrc { background: none; cursor: pointer;
  }
  .addsrc { display: inline-flex; align-items: center; height: 34px; padding: 0 14px; border-radius: var(--amp-radius-pill); border: 1px dashed var(--amp-border); color: var(--amp-text); font: 600 13px var(--amp-font); text-decoration: none; }
  .split { display: grid; grid-template-columns: minmax(0, 1fr) clamp(320px, 32%, 560px); gap: 16px; align-items: start; }
  @media (max-width: 980px) { .split { grid-template-columns: minmax(0, 1fr); } }
  .main, .side { display: flex; flex-direction: column; gap: 12px; min-width: 0; }
  .empty, .hint { align-items: flex-start; }
  .empty span, .hint span { color: var(--amp-text-soft); font-size: 13px; max-width: 560px; }
  .plhead { display: flex; gap: 16px; align-items: center; flex-wrap: wrap; }
  .plart { width: 96px; height: 96px; flex: none; border-radius: var(--amp-radius-md); object-fit: cover; }
  .grad { background: linear-gradient(135deg, var(--amp-accent-violet), var(--amp-danger), var(--amp-warn)); }
  .plhead h2 { font-size: 26px; }
  .stack { display: flex; height: 6px; max-width: 320px; border-radius: 3px; overflow: hidden; background: var(--amp-raised); margin-top: 4px; }
  .stack .have { background: var(--amp-ok); } .stack .check { background: var(--amp-warn); } .stack .miss { background: var(--amp-danger); }
  .okt { color: var(--amp-ok); } .warnt { color: var(--amp-warn); } .badt { color: var(--amp-danger-soft); }
  .placts { display: flex; flex-direction: column; gap: 8px; min-width: 220px; }
  .get { border: 0; background: var(--amp-danger); color: var(--amp-text); }
  .same { border: 0; background: var(--amp-warn); color: var(--amp-bg-deep); }
  .filters { display: flex; gap: 8px; flex-wrap: wrap; }
  .tracks { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 4px; }
  .tracks li { display: flex; align-items: center; gap: 12px; padding: 8px 10px; border-radius: var(--amp-radius-md); border-left: 3px solid transparent; flex-wrap: wrap; }
  .tracks li.missing { background: color-mix(in srgb, var(--amp-danger) 8%, transparent); border-left-color: var(--amp-danger); }
  .tracks li.missing .txt b { color: var(--amp-danger-soft); }
  .tracks li.check { background: color-mix(in srgb, var(--amp-warn) 8%, transparent); border-left-color: var(--amp-warn); }
  .n { width: 20px; text-align: right; font-size: 12px; color: var(--amp-text-dim); }
  .tile { width: 40px; height: 40px; flex: none; border-radius: var(--amp-radius-sm); }
  .txt { flex: 1 1 160px; min-width: 0; display: flex; flex-direction: column; }
  .txt b { font-size: 14px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .len { font-size: 12px; color: var(--amp-text-dim); font-variant-numeric: tabular-nums; }
  .st { width: 190px; font: 600 12px var(--amp-font); color: var(--amp-ok); }
  li.missing .st { color: var(--amp-danger-soft); } li.check .st { color: var(--amp-warn); }
  .acts { display: flex; gap: 6px; min-width: 120px; justify-content: flex-end; }
  .wtitle { display: flex; flex-direction: column; gap: 4px; }
  .want { border-color: color-mix(in srgb, var(--amp-danger) 45%, transparent); }
  .want.done { border-color: color-mix(in srgb, var(--amp-ok) 45%, transparent); }
  .whead { display: flex; align-items: center; gap: 12px; }
  .wt { color: var(--amp-danger-soft); }
  .want.done .wt { color: var(--amp-text); }
  .x { width: 32px; height: 32px; flex: none; display: flex; align-items: center; justify-content: center; border: 0; border-radius: var(--amp-radius-sm); background: var(--amp-raised-low); color: var(--amp-text-muted); cursor: pointer; }
  .wrow { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
  .grow { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  code { flex: 1 1 240px; padding: 8px 12px; border-radius: var(--amp-radius-sm); background: var(--amp-field); font-size: 13px; user-select: all; }
  .field { flex: 1 1 240px; font: inherit; font-size: 14px; padding: 8px 12px; border-radius: var(--amp-radius-sm); border: 1px dashed var(--amp-border); background: transparent; color: var(--amp-text); }
  .steps { display: flex; gap: 6px; flex-wrap: wrap; }
  .step { padding: 3px 8px; border-radius: var(--amp-radius-sm); background: var(--amp-raised-low); color: var(--amp-text-dim); font: 700 11px var(--amp-font); }
  .step.ok { background: color-mix(in srgb, var(--amp-ok) 14%, transparent); color: var(--amp-ok-soft); }
  .step.now { background: color-mix(in srgb, var(--amp-accent) 16%, transparent); color: var(--amp-accent); }
  .bar { display: block; flex: 0 1 180px; height: 4px; border-radius: 2px; background: var(--amp-raised); overflow: hidden; }
  .bar span { display: block; height: 100%; background: var(--amp-accent); }
  .kv { display: flex; align-items: center; justify-content: space-between; gap: 10px; font-size: 13px; }
  .kv > span:first-child { color: var(--amp-text-muted); }
  .fmts { display: flex; flex-wrap: wrap; gap: 4px; flex-wrap: wrap; justify-content: flex-end; }
  .queue .txt b, .queue .txt .meta { white-space: normal; overflow-wrap: anywhere; }
  .qhead { display: flex; flex-wrap: wrap; align-items: baseline; justify-content: space-between; gap: 8px; }
  .queue, .recent { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 8px; }
  .queue li { display: flex; align-items: center; gap: 8px; }
  .queue .bar { margin-top: 4px; flex: none; width: 100%; }
  .meta.ok { color: var(--amp-ok); } .meta.bad { color: var(--amp-danger-soft); } .meta.run { color: var(--amp-accent); }
  .recent li { display: flex; justify-content: space-between; gap: 8px; font-size: 13px; }
  .note.perm { display: flex; align-items: center; gap: 10px; justify-content: space-between; }
  .note { margin: 0; padding: 10px 12px; border-radius: var(--amp-radius); background: color-mix(in srgb, var(--amp-warn) 14%, transparent); color: var(--amp-warn-soft); font-size: 13px; }
  .dim { margin: 0; color: var(--amp-text-dim); font-size: 13px; }
  .fine { margin: 0; font-size: 12px; color: var(--amp-text-dim); }
  .link { background: none; border: 0; padding: 0; font: inherit; color: var(--amp-accent); text-decoration: underline; cursor: pointer; }
  .link.plain { color: var(--amp-text); text-decoration: none; text-align: left; }
  @media (max-width: 720px) { .st { width: auto; } .acts { min-width: 0; } }
  .choice.upload { position: relative; cursor: pointer; }
  .choice.upload input[type='file'] { position: absolute; inset: 0; opacity: 0; cursor: pointer; }
  .choice.upload:focus-within { outline: 2px solid var(--amp-accent); outline-offset: 2px; }
  .or { color: var(--amp-text-dim); font-size: 13px; margin: 10px 0 4px; }
  .tstate.run { color: var(--amp-info-soft); } .tstate.done { color: var(--amp-ok); } .tstate.fail { color: var(--amp-danger-soft); }
</style>
