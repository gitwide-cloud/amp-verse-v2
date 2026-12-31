<script lang="ts" module>
  // The last list shown, so opening Library again shows it at once while it refreshes.
  let remembered: { songs: unknown[], total: number, stats: unknown } | null = null

  // Column headers explain themselves: hover on desktop, the ? button everywhere.
  const COLS = [
    { name: '♥', short: '♥', about: 'Songs you like. Skipping a song is in its ☰ menu.' },
    { name: 'On', short: 'On', about: 'Which devices have the file: PC, phone, your server.' },
    { name: 'BPM', short: 'BPM', about: 'Beats per minute, from analysis.' },
    { name: 'Key', short: 'Key', about: 'Musical key in Camelot notation (like 8A), for mixing songs that sound good together.' },
    { name: 'Energy', short: 'Energy', about: 'How intense the song feels, 1 to 10, from analysis.' },
    { name: 'Rating', short: 'Rating', about: 'Who it suits: All ages, Teen, Explicit or Adult. Unrated until someone sets it.' },
    { name: 'Analysis', short: 'Done', about: 'Empty box: waiting. Filling box: analysing now. Ticked box: analysed. Warning: failed.' },
  ]
  let colsHelp = $state(false)
</script>

<script lang="ts">
  import AnalysisMark from '../components/AnalysisMark.svelte'
  import { onMount, tick, untrack } from 'svelte'
  import { libSearch } from '../lib/lib-search.svelte'
  import { Chip, Icon, IconButton, MenuButton, Pill, SearchField, type MenuItem } from '@amp/kit'
  import PartnerDiff from '../components/partners/PartnerDiff.svelte'
  import { hostCommand, inApp } from '@amp/api'
  import { Dialog, HoldButton, FIRST_ROWS, afterStage } from '@amp/kit'
  import { scans } from '../lib/scans.svelte'
  import { call, listen, EngineError } from '../lib/engine'
  import { rememberLabels } from '../lib/songs'
  import { player } from '../lib/player.svelte'
  import { skips } from '../lib/skips.svelte'
  import { likes } from '../lib/likes.svelte'
  import PlayAllBar from '../components/PlayAllBar.svelte'
  import { stationItem } from '../components/StationDialog.svelte'
  import SongEditor from '../components/SongEditor.svelte'
  import { editSongItems, edits } from '../components/EditSong.svelte'
  import MiniEditor from '../components/library/MiniEditor.svelte'
  import Energy5 from '../components/library/Energy5.svelte'
  import RatingChip from '../components/library/RatingChip.svelte'
  import { target } from '../lib/target.svelte'
  import AddFolderDialog from '../components/AddFolderDialog.svelte'
  import {
    analysisLabel, analysisTone, deviceShort, tileColor, toRow, toStats,
    type LibraryStats, type SongPage, type SongRow,
  } from '../lib/library'

  interface Source {
    songs: (q: { query: string, offset: number, limit: number } & Record<string, unknown>) => Promise<SongPage>
    stats: () => Promise<LibraryStats>
  }
  const engine: Source = {
    songs: async q => {
      const page = await call<{ songs: Record<string, unknown>[], total: number, did_you_mean?: string | null }>('library', 'songs', q)
      const songs = page.songs.map(toRow)
      rememberLabels(songs)
      return { songs, total: page.total, did_you_mean: page.did_you_mean ?? null }
    },
    stats: async () => toStats(await call<Record<string, unknown>>('library', 'stats')),
  }
  interface Props { source?: Source, onstats?: (s: LibraryStats) => void }
  let { source = engine, onstats }: Props = $props()

  const PAGE = 150
  let device = $state('All devices')
  let songs: SongRow[] = $state((remembered?.songs as SongRow[]) ?? [])
  let total = $state(remembered?.total ?? 0)
  let didYouMean: string | null = $state(null)
  let stats: LibraryStats | null = $state((remembered?.stats as LibraryStats) ?? null)
  let selectedId: string | null = $state(null)
  // Phones: the details open as a sheet over the list when a song is tapped.
  let sheet = $state(false)
  let status: 'loading' | 'ready' | 'missing' | 'error' = $state(remembered ? 'ready' : 'loading')
  // Draw the first rows while the screen opens, the rest right after.
  let opened = $state(false)
  onMount(() => afterStage(() => (opened = true)))
  let problem = $state('')

  // Filters (☰ funnel next to the search). The server filters too when it knows `on` / `analysis`;
  // older servers ignore them, so the list is filtered here as well.
  type AnalysisFilter = 'any' | 'waiting' | 'done' | 'failed'
  let analysisFilter: AnalysisFilter = $state('any')
  let filterOpen = $state(false)
  let searchOpen = $state(!!libSearch.q)
  let searchPanel: HTMLDivElement
  async function toggleSearch() {
    searchOpen = !searchOpen
    if (!searchOpen) {
      libSearch.q = ''
      return
    }
    await tick()
    searchPanel?.querySelector('input')?.focus()
  }
  let seenDevices = $state(new Set<string>())
  $effect(() => { const add = songs.flatMap(s => s.on).filter(d => !seenDevices.has(d)); if (add.length) seenDevices = new Set([...seenDevices, ...add]) })
  const devices = $derived([...new Set(['All devices', ...(stats?.deviceNames ?? seenDevices)])])
  const doneStates = new Set(['done', 'yours', 'new_cues'])
  const analysisOk = (a: string) => analysisFilter === 'any' || (analysisFilter === 'done' ? doneStates.has(a) : analysisFilter === 'waiting' ? (a === 'waiting' || a === 'running') : a === 'failed')
  // Tag and analysis filters. Empty means off.
  interface More { genre: string, tag: string, bpmMin: string, bpmMax: string, energyMin: string, energyMax: string, keys: string[] }
  const NO_MORE: More = { genre: '', tag: '', bpmMin: '', bpmMax: '', energyMin: '', energyMax: '', keys: [] }
  let f: More = $state({ ...NO_MORE })
  const numOr = (v: string) => (v.trim() === '' || !Number.isFinite(Number(v)) ? null : Number(v))
  const has = (hay: (string | null | undefined)[], needle: string) => { const n = needle.trim().toLowerCase(); return !n || hay.some(h => h?.toLowerCase().includes(n)) }
  const inRange = (v: number | null, lo: string, hi: string) => {
    const a = numOr(lo), b = numOr(hi)
    if (a === null && b === null) return true
    return v !== null && (a === null || v >= a) && (b === null || v <= b)
  }
  const moreOk = (s: SongRow) =>
    inRange(s.bpm, f.bpmMin, f.bpmMax) && inRange(s.energy, f.energyMin, f.energyMax)
    && (!f.keys.length || (!!s.key && f.keys.includes(s.key)))
    // Genre and tags only narrow locally when the server sent them; otherwise the server filters (issue 313).
    && (!f.genre.trim() || s.genre === undefined || has([s.genre], f.genre))
    && (!f.tag.trim() || (s.album === undefined && s.year === undefined) || has([s.title, s.artist, s.album, s.year, s.genre], f.tag))
  const matchesFilters = (s: SongRow) => (device === 'All devices' || s.on.includes(device)) && analysisOk(String(s.analysis)) && moreOk(s)
  const shown = $derived(songs.filter(matchesFilters))
  const moreCount = $derived([f.genre.trim(), f.tag.trim(), f.bpmMin || f.bpmMax, f.energyMin || f.energyMax, f.keys.length].filter(Boolean).length)
  const filtersOn = $derived((device !== 'All devices' ? 1 : 0) + (analysisFilter !== 'any' ? 1 : 0) + moreCount)
  const filterParams = () => ({
    ...(device !== 'All devices' ? { device } : {}), ...(analysisFilter !== 'any' ? { analysis: analysisFilter } : {}),
    ...(f.genre.trim() ? { genre: f.genre.trim() } : {}), ...(f.tag.trim() ? { tag: f.tag.trim() } : {}),
    ...(numOr(f.bpmMin) !== null ? { bpm_min: numOr(f.bpmMin) } : {}), ...(numOr(f.bpmMax) !== null ? { bpm_max: numOr(f.bpmMax) } : {}),
    ...(numOr(f.energyMin) !== null ? { energy_min: numOr(f.energyMin) } : {}), ...(numOr(f.energyMax) !== null ? { energy_max: numOr(f.energyMax) } : {}),
    ...(f.keys.length ? { keys: [...f.keys] } : {}),
  })
  const CAMELOT = Array.from({ length: 12 }, (_, i) => [`${i + 1}A`, `${i + 1}B`]).flat()
  const toggleKey = (k: string) => { f.keys = f.keys.includes(k) ? f.keys.filter(x => x !== k) : [...f.keys, k] }
  let refilter: ReturnType<typeof setTimeout>
  const applyMore = () => { clearTimeout(refilter); refilter = setTimeout(() => void load(), 300) }
  let linked = $state<SongRow | null>(null)
  let linkedId = $state('')
  const selected = $derived(shown.find(s => s.id === selectedId) ?? (linked?.id === selectedId ? linked : shown[0]))

  let ticket = 0
  let nextOffset = $state(remembered?.songs.length ?? 0)
  let loadingMore = $state(false)
  let replacing = false
  async function load() {
    const mine = ++ticket
    replacing = true
    try {
      const page = await source.songs({ query: libSearch.q, offset: 0, limit: PAGE, ...filterParams() })
      if (mine !== ticket) return
      songs = page.songs; nextOffset = songs.length; total = songs.length ? page.total : 0
      didYouMean = page.did_you_mean ?? null; status = 'ready'
      if (!libSearch.q && !filtersOn) remembered = { songs: page.songs, total, stats }
    } catch (e) {
      if (mine !== ticket) return
      if (e instanceof EngineError && e.missing) status = 'missing'
      else { status = 'error'; problem = e instanceof Error ? e.message : String(e) }
    } finally { if (mine === ticket) replacing = false }
  }

  async function more() {
    if (replacing || loadingMore || status !== 'ready' || nextOffset >= total) return
    const mine = ticket; loadingMore = true
    try {
      const page = await source.songs({ query: libSearch.q, offset: nextOffset, limit: PAGE, ...filterParams() })
      if (mine !== ticket) return
      const have = new Set(songs.map(x => x.id))
      songs = [...songs, ...page.songs.filter(x => !have.has(x.id))]
      nextOffset += page.songs.length
      total = page.songs.length ? page.total : nextOffset
    } catch { /* the next scroll tries again */ }
    finally { loadingMore = false }
  }
  function nearEnd(node: HTMLElement) {
    const io = new IntersectionObserver(es => { if (es.some(e => e.isIntersecting)) void more() }, { rootMargin: '600px' })
    io.observe(node)
    return { destroy: () => io.disconnect() }
  }
  // Bulk actions need every matching ID, but only scrolling should add rows to the DOM.
  async function matchingIds() {
    const params = { query: libSearch.q, ...filterParams() }
    const ids = new Set<string>()
    for (let offset = 0; ; ) {
      const page = await source.songs({ ...params, offset, limit: 1000 })
      if (JSON.stringify(params) !== JSON.stringify({ query: libSearch.q, ...filterParams() })) throw new Error('The filters changed. Try again.')
      for (const song of page.songs) if (matchesFilters(song)) ids.add(song.id)
      offset += page.songs.length
      if (!page.songs.length || offset >= page.total) return [...ids]
    }
  }
  async function selectAll() {
    const before = picked
    try {
      const ids = await matchingIds()
      if (picking && picked === before) picked = new Set(ids)
    } catch (e) { say((e as Error).message) }
  }
  function setFilter(next: { device?: string, analysis?: AnalysisFilter }) {
    if (next.device !== undefined) device = next.device
    if (next.analysis !== undefined) analysisFilter = next.analysis
    clearTimeout(refilter)
    void load()
  }

  let first = true
  $effect(() => {
    libSearch.q
    if (first) { first = false; untrack(() => void load()); return }
    const typing = setTimeout(load, 180)
    return () => clearTimeout(typing)
  })
  onMount(() => {
    let timer: ReturnType<typeof setTimeout> | undefined
    let closed = false
    let refreshing = false
    let pendingReload = false
    let reset = false
    let dirty = new Set<string>()
    async function refresh() {
      timer = undefined
      refreshing = true
      const reload = pendingReload
      const replace = reset
      const changed = dirty
      dirty = new Set()
      reset = pendingReload = false
      try {
        const s = await source.stats()
        if (closed) return
        stats = s; onstats?.(s)
        if (remembered) remembered.stats = s
        if (!reload) return
        if (replacing || loadingMore) {
          for (const id of changed) dirty.add(id)
          pendingReload = true; reset ||= replace; return
        }
        // A changed song can enter or leave a filtered result, shifting every offset.
        if (replace || nextOffset <= PAGE || (changed.size && (libSearch.q || filtersOn))) await load()
        else {
          const mine = ticket
          const page = await source.songs({ query: libSearch.q, offset: 0, limit: 1, ...filterParams() })
          if (mine !== ticket) return
          total = page.total
          const ids = songs.filter(s => changed.has(s.id)).map(s => s.id)
          for (let start = 0; start < ids.length; start += PAGE) {
            const rows = await call<{ songs: Record<string, unknown>[], missing: string[] }>(
              'library', 'songs_by_ids', { ids: ids.slice(start, start + PAGE) }
            )
            if (mine !== ticket) return
            if (rows.missing.length) { await load(); return }
            const patch = new Map(rows.songs.map(toRow).map(row => [row.id, row] as const))
            songs = songs.map(row => patch.get(row.id) ?? row)
          }
          if (!libSearch.q && !filtersOn && ids.length) remembered = { songs: songs.slice(0, PAGE), total, stats }
        }
      } catch {
        // Preserve invalidations for the next event without polling a disconnected server.
        for (const id of changed) dirty.add(id)
        reset ||= replace
      }
      finally {
        refreshing = false
        if (pendingReload && !closed) schedule()
      }
    }
    function schedule() {
      if (!timer && !refreshing) timer = setTimeout(refresh, 800)
    }
    void refresh()
    const stop = listen(['library.changed'], ev => {
      pendingReload = true
      const change = ev.data as { catalog_append?: boolean, removed?: string[], added?: string[], changed?: string[] }
      for (const id of change?.changed ?? []) dirty.add(id)
      // Empty invalidations also cover profile changes and loss of access.
      if (!change?.catalog_append && (change?.removed?.length || change?.added?.length || !change?.changed?.length)) reset = true
      if (!change?.catalog_append && !timer && !refreshing) void loadOffline()
      schedule()
    })
    return () => { closed = true; ticket++; clearTimeout(timer); clearTimeout(refilter); stop() }
  })
  // Songs from your server: keep a copy on this device for offline (library.download), one at a time.
  // Songs on this device: send a copy to your server (server.upload_song); the server analyses it.
  const isServer = (id: string) => id.startsWith('server:')
  let kept = $state(new Set<string>())
  let getting = $state<Record<string, { got: number, size: number, state: string }>>({})
  let sending = $state<Record<string, number>>({})
  let offlineQueue: string[] = []
  // Send to my server only makes sense on a device paired with a server, not on the server itself.
  let canSend = $state(false)
  async function loadOffline() {
    try { const st = await call<{ host: boolean, paired: boolean }>('server', 'remote_status', {}); canSend = !st.host && st.paired } catch { canSend = false }
    try { const d = await call<{ ids: string[], active: string | null }>('library', 'downloads', {}); kept = new Set(d.ids) } catch { /* not paired, or an older engine */ }
  }
  onMount(() => {
    void loadOffline()
    return listen(['library.download', 'server.upload_progress'], ev => {
      if (ev.topic === 'library.download') {
        const d = ev.data as { id: string, state: string, got: number, size: number }
        getting = { ...getting, [d.id]: d }
        if (d.state === 'done') { kept = new Set([...kept, d.id]); const { [d.id]: _, ...rest } = getting; getting = rest; void nextOffline() }
        if (d.state === 'failed') { say('A download stopped. Choose Keep on this device again to resume it.'); offlineQueue = [] }
      } else {
        const d = ev.data as { id: string, bytes: number, total: number }
        sending = { ...sending, [d.id]: d.total ? Math.floor((d.bytes / d.total) * 100) : 0 }
      }
    })
  })
  async function keepOffline(ids: string[]) {
    const fresh = ids.filter(id => isServer(id) && !kept.has(id))
    if (!fresh.length) { say(ids.some(isServer) ? 'Already on this device.' : 'Those songs are already on this device.'); return }
    offlineQueue.push(...fresh.filter(id => !offlineQueue.includes(id)))
    say(fresh.length === 1 ? 'Saving to this device…' : `Saving ${fresh.length.toLocaleString()} songs to this device, one at a time…`)
    if (!Object.keys(getting).length) await nextOffline()
  }
  async function nextOffline() {
    const id = offlineQueue.shift()
    if (!id) return
    try {
      const r = await call<{ state: string }>('library', 'download', { id })
      if (r.state === 'done') { kept = new Set([...kept, id]); void nextOffline() }
    } catch (e) {
      if (e instanceof EngineError && e.code === 'busy') { offlineQueue.unshift(id); return }
      say((e as Error).message || 'Couldn\'t save that song.'); void nextOffline()
    }
  }
  async function removeOffline(id: string) {
    try { await call('library', 'remove_download', { id }); kept = new Set([...kept].filter(x => x !== id)); say('Removed from this device. It still plays from your server.') }
    catch (e) { say((e as Error).message || 'Couldn\'t remove it.') }
  }
  async function sendToServer(ids: string[]) {
    const local = ids.filter(id => !isServer(id))
    let n = 0
    for (const id of local) {
      sending = { ...sending, [id]: 0 }
      try { await call('server', 'upload_song', { id }); n++ }
      catch (e) {
        say(e instanceof EngineError && e.code === 'not_found' ? 'Pair with your AMP Verse server in Remote first.' : (e as Error).message || 'Couldn\'t send that song.')
        const { [id]: _, ...rest } = sending; sending = rest; break
      }
      const { [id]: _, ...rest } = sending; sending = rest
    }
    if (n) say(n === 1 ? 'Sent to your server. It will be analysed there.' : `${n.toLocaleString()} songs sent to your server. They'll be analysed there.`)
  }
  const pctOf = (id: string) => { const g = getting[id]; return g && g.size ? Math.floor((g.got / g.size) * 100) : 0 }

  const android = inApp() && /Android/i.test(navigator.userAgent)
  type Verified = { id: string, bytes: number, sha256: string, backed_up: boolean, android_confirmation?: boolean }
  let cleanup = $state<{ title: string, files: Verified[], skipped: number, checking: boolean, error: string } | null>(null)
  let badges = $state(new Set<string>())
  let releaseBusy = $state(false)
  let previewRun = 0
  function cancelPreview() { if (!releaseBusy) { previewRun++; cleanup = null } }
  async function previewFiles(ids: string[], title: string) {
    const runId = ++previewRun
    cleanup = { title, files: [], skipped: 0, checking: true, error: '' }
    for (const id of new Set(ids)) {
      if (runId !== previewRun || !cleanup) return
      try {
        const f = await call<Verified>('library', 'cleanup_preview', { id })
        if (runId !== previewRun || !cleanup) return
        if (!f.backed_up || f.id !== id || !/^[0-9a-f]{64}$/.test(f.sha256)) throw new Error('Unverified')
        cleanup.files.push(f)
        badges = new Set(badges).add(id)
      } catch {
        if (runId !== previewRun || !cleanup) return
        cleanup.skipped++
        badges = new Set([...badges].filter(v => v !== id))
      }
    }
    if (cleanup && runId === previewRun) cleanup.checking = false
  }
  async function releaseLocal() {
    if (!cleanup || releaseBusy || cleanup.checking) return
    releaseBusy = true
    try {
      const original = cleanup.files.find(f => f.android_confirmation)
      if (original) {
        await hostCommand('request_music_cleanup', { id: original.id, sha256: original.sha256, confirm: true })
        say('Confirm on Android. Rescan the folder after removal.')
      } else {
        for (const f of cleanup.files) {
          await call('library', 'cleanup_remove', { id: f.id, sha256: f.sha256, confirm: true })
          kept = new Set([...kept].filter(id => id !== f.id))
          badges = new Set([...badges].filter(id => id !== f.id))
        }
        say('Local copies removed. You can stream or download them again.')
      }
      cleanup = null
      stopPicking()
    } catch (e) {
      if (cleanup) cleanup.error = (e as Error).message || 'Refresh the list and check your server connection.'
    } finally { releaseBusy = false; void loadOffline() }
  }
  let addingFolder = $state(false)
  let pickFor: { title: string, ids: string[] } | null = $state(null)
  let lists: { id: string, name: string, smart: boolean }[] = $state([])
  let newList = $state('')
  let toast = $state('')
  let toastTimer: ReturnType<typeof setTimeout>
  function say(text: string) { toast = text; clearTimeout(toastTimer); toastTimer = setTimeout(() => (toast = ''), 2600) }
  const run = (p: Promise<unknown>, done?: string) => p.then(() => done && say(done)).catch(e => say((e as Error).message))

  async function openPicker(s: SongRow | string[]) {
    pickFor = Array.isArray(s) ? { title: `${s.length.toLocaleString()} songs`, ids: s } : { title: s.title, ids: [s.id] }; newList = ''
    try { lists = (await call<typeof lists>('playlists', 'list')).filter(l => !l.smart) } catch { lists = [] }
  }
  async function addTo(id: string, name: string) {
    const s = pickFor; pickFor = null
    if (s) await run(call('playlists', 'add', { id, song_ids: s.ids }), `Added to ${name}`)
  }
  async function addToNew() {
    const name = newList.trim(); if (!name || !pickFor) return
    try { const r = await call<{ id: string }>('playlists', 'create', { name }); await addTo(r.id, name) } catch (e) { say((e as Error).message) }
  }

  // Pick several songs and change them together: long-press a row (or ☰ › Select songs), tap
  // more, then use the bar at the bottom.
  let picking = $state(false)
  let picked: Set<string> = $state(new Set())
  function togglePick(id: string) { const n = new Set(picked); if (n.has(id)) n.delete(id); else n.add(id); picked = n; if (!n.size) picking = false }
  function startPicking(id?: string) { picking = true; picked = new Set(id ? [id] : []) }
  function stopPicking() { picking = false; picked = new Set() }
  let press: ReturnType<typeof setTimeout> | undefined
  let pressed = false
  function rowDown(id: string) { pressed = false; clearTimeout(press); press = setTimeout(() => { pressed = true; if (!picking) startPicking(id); else togglePick(id); navigator.vibrate?.(15) }, 480) }
  function rowUp() { clearTimeout(press) }
  function rowClick(s: SongRow) {
    if (pressed) { pressed = false; return }
    if (picking) togglePick(s.id); else { selectedId = s.id; sheet = true; pane = 'song' }
  }
  // Right side (issue 360): the playlist you're adding to, or the song you clicked.
  let pane: 'target' | 'song' = $state('target')
  // An advanced edit can target a song outside this page or the current filter.
  $effect(() => {
    const review = location.hash.match(/^#\/library\/songs\/review\/([^/]+)$/)
    if (review) {
      try { linkedId = selectedId = decodeURIComponent(review[1]) } catch { return }
      pane = 'song'
      sheet = true
      return
    }
    const id = edits.focused
    if (!id || !location.hash.startsWith('#/library/songs/edit/')) return
    linkedId = selectedId = id
    pane = 'song'
    sheet = true
  })
  $effect(() => {
    const id = selectedId
    if (!id || id !== linkedId || shown.some(s => s.id === id)) return
    void edits.revision
    let live = true
    call<{ songs: Record<string, unknown>[] }>('library', 'songs_by_ids', { ids: [id] })
      .then(({ songs }) => { if (live) linked = songs[0] ? toRow(songs[0]) : null })
      .catch(() => { if (live) linked = null })
    return () => { live = false }
  })
  async function addToTarget(s: SongRow) {
    try { await target.add([s.id]); say(`Added ${s.title}`) } catch (e) { say((e as Error).message) }
  }
  function dragSong(e: DragEvent, s: SongRow) {
    const ids = picking && picked.has(s.id) ? [...picked] : [s.id]
    e.dataTransfer?.setData('application/x-amp-songs', JSON.stringify(ids))
    e.dataTransfer?.setData('text/plain', s.title)
  }
  async function analysePicked() {
    const ids = [...picked]
    try { await call('genius', 'analyze', { ids, priority: 'normal' }); say(`Analysing ${ids.length.toLocaleString()} songs in the background`); stopPicking() }
    catch (e) { say((e as Error).message) }
  }

  // Play or pause the song open in the details, right next to its ☰.
  const isCurrent = (s: SongRow) => player.song === s.id
  function playPause(s: SongRow) {
    if (isCurrent(s)) return run(player.toggle())
    const ids = skips.playable(shown.map(x => x.id), s.id)
    return run(player.playSongs(ids, Math.max(0, ids.indexOf(s.id))))
  }

  // The "Set up your library" guide above has its own Add a music folder; don't offer a second one.
  const setupShown = (() => { try { return localStorage.getItem('amp.librarySetup.hidden') !== '1' } catch { return true } })()

  // Songs are always listed on the server; who sees lists and what's backed up is set in Remote › Profiles.

  type Retry = { state: 'sending' | 'queued' | 'running' | 'failed' | 'stale' | 'done', text: string }
  let retries = $state<Record<string, Retry>>({})
  const retry = $derived(selected && retries[selected.id])
  onMount(() => listen(['genius.progress', 'genius.done'], ev => {
    const { id, stage, analysis_error, message, retrying } = ev.data as {
      id: string, stage: string, analysis_error?: string, message?: string, retrying?: boolean
    }
    if (!retries[id] || retries[id].state === 'done') return
    if (stage === 'failed' || analysis_error) {
      retries[id] = { state: 'failed', text: analysis_error || message || 'Genius could not analyse this file.' }
    } else if (stage === 'done' || (ev.topic === 'genius.done' && stage === 'deep')) {
      retries[id] = { state: 'done', text: 'Analysis complete.' }
    } else {
      retries[id] = { state: 'running', text: retrying ? 'Waiting to retry…' : stage === 'deep' ? 'Running deep analysis…' : 'Analysing song…' }
    }
  }))
  $effect(() => {
    if (!selected || !retry || retry.state === 'failed' || retry.state === 'stale') return
    const id = selected.id
    const complete = retry.state === 'done'
    const timer = setTimeout(() => {
      if (complete) delete retries[id]
      else retries[id] = { state: 'stale', text: 'No recent update from Genius. The song may still be queued. Check Library → Analysis or try again.' }
    }, complete ? 5000 : 60000)
    return () => clearTimeout(timer)
  })
  async function retryAnalysis(id: string) {
    if (retries[id]?.state === 'sending') return
    retries[id] = { state: 'sending', text: 'Requesting analysis…' }
    try {
      const reply = await call<{ queued?: number }>('genius', 'analyze', { ids: [id], priority: 'recent' })
      if (retries[id]?.state === 'sending') {
        retries[id] = { state: 'queued', text: reply?.queued ? 'Queued for analysis · ' + reply.queued.toLocaleString() + ' total in queue' : 'Analysis requested. Waiting for Genius…' }
      }
    } catch (e) {
      if (retries[id]?.state === 'sending') retries[id] = { state: 'failed', text: (e as Error).message || 'Could not request analysis.' }
    }
  }

  const soon = (label: string, engine: string, divider = false): MenuItem => ({ label, hint: `Comes with ${engine}`, divider, onselect: () => say(`${label} arrives with ${engine}.`) })
  const addItems: MenuItem[] = [
    { label: 'Add music folder', onselect: () => (addingFolder = true) },
    { label: 'Scan sources now', hint: 'Runs in the background', onselect: () => void scans.rescan() },
    soon('Import playlist', 'the Playlists screen', true),
    soon('Download with the Downloader add-on', 'the Downloader add-on'),
    { label: 'Select songs…', hint: 'Or long-press a song', divider: true, onselect: () => startPicking() },
  ]
  import { libraryMenu } from '../lib/libraryActions'
  const songItems = (s: SongRow): MenuItem[] => libraryMenu(([
    { label: 'Play now', onselect: () => { const ids = skips.playable(shown.map(x => x.id), s.id); run(player.playSongs(ids, Math.max(0, ids.indexOf(s.id)))) } },
    { label: skips.has(s.id) ? 'Stop skipping this song' : 'Skip in Play all and Shuffle', onselect: () => skips.toggle(s.id) },
    { label: 'Play next', hint: 'After the current song', onselect: () => run(call('player', 'enqueue', { ids: [s.id], position: 'next' }), 'Plays next') },
    { label: 'Add to queue', onselect: () => run(call('player', 'enqueue', { ids: [s.id], position: 'end' }), 'Added to the queue') },
    { label: 'Add to playlist…', onselect: () => openPicker(s) },
    stationItem(s.id, s.title),
    isServer(s.id)
      ? (kept.has(s.id)
        ? android ? { label: 'Check backup & free space…', divider: true, onselect: () => void previewFiles([s.id], s.title) }
        : { label: 'Remove from this device', hint: 'Keeps playing from your server', divider: true, onselect: () => void removeOffline(s.id) }
        : getting[s.id]
          ? { label: `Saving… ${pctOf(s.id)}%`, hint: 'One song at a time', divider: true, onselect: () => {} }
          : { label: 'Keep on this device', hint: 'Plays without the server', divider: true, onselect: () => void keepOffline([s.id]) })
      : !canSend ? null
      : s.id in sending
        ? { label: `Sending to server… ${sending[s.id]}%`, divider: true, onselect: () => {} }
        : { label: 'Send to my server', hint: 'Your server keeps and analyses a copy', divider: true, onselect: () => void sendToServer([s.id]) },
    android && canSend && !isServer(s.id) ? { label: 'Check backup & free space…', onselect: () => void previewFiles([s.id], s.title) } : null,
    soon('Re-analyze', 'Genius'),
    soon('Edit cues & energy', 'Genius'),
    ...editSongItems(s.id),
  ] as (MenuItem | null)[]).filter((x): x is MenuItem => !!x), { target: { song_id: s.id }, say })
  const bulkActions = $derived(picking && picked.size ? libraryMenu([], { target: { song_ids: [...picked] }, say }) : [])
  const subtitle = (s: SongRow) => [s.artist, s.bpm && `${Math.round(s.bpm)} BPM`, s.key].filter(Boolean).join(' · ')
  const art = (s: SongRow) => s.art ? `center/cover url("${s.art}")` : tileColor(s.id)
  const ANALYSIS_FILTERS: { id: AnalysisFilter, name: string }[] = [
    { id: 'any', name: 'Any' }, { id: 'done', name: 'Analysed' }, { id: 'waiting', name: 'Waiting' }, { id: 'failed', name: 'Failed' },
  ]
  const padColors = ['#ef4444', '#f59e0b', '#facc15', '#3ddc84', '#22d3ee', '#3b82f6', '#a78bfa', '#f472b6']
</script>

<main>
  <div class="bar">
    <span class="filter-btn"><IconButton icon="filter" label={filtersOn ? `Filters, ${filtersOn} on` : 'Filters'} tone={filtersOn ? 'accent' : 'raised'} onclick={() => (filterOpen = true)} />{#if filtersOn}<span class="fcount" aria-hidden="true">{filtersOn}</span>{/if}</span>
    <MenuButton label="Add music and import" title="Add music" subtitle="To the library on every device"
      swatch="var(--amp-accent)" items={addItems} />
    <button class="amp-btn" aria-label={searchOpen ? 'Close and clear song search' : 'Search songs and artists'}
      aria-expanded={searchOpen} onclick={toggleSearch}><Icon name="search" size={18} /></button>
    {#if searchOpen}
      <div class="song-search" bind:this={searchPanel}>
        <SearchField bind:value={libSearch.q} placeholder="Search songs and artists" label="Search songs and artists" />
      </div>
    {/if}
  </div>

  {#if devices.length > 1 || device !== 'All devices'}
    <div class="chips" role="group" aria-label="Song location">
      {#each devices as d (d)}
        <Chip selected={device === d} onclick={() => setFilter({ device: d })}>{d}</Chip>
      {/each}
    </div>
  {/if}

  {#if filtersOn}
    <div class="chips" role="group" aria-label="Filters on">
      {#if device !== 'All devices'}<Chip selected dot="var(--amp-ok)" onclick={() => setFilter({ device: 'All devices' })}>{device} ✕</Chip>{/if}
      {#if analysisFilter !== 'any'}<Chip selected onclick={() => setFilter({ analysis: 'any' })}>{ANALYSIS_FILTERS.find(a => a.id === analysisFilter)?.name} ✕</Chip>{/if}
      {#if f.genre.trim()}<Chip selected onclick={() => { f.genre = ''; void load() }}>Genre: {f.genre} ✕</Chip>{/if}
      {#if f.tag.trim()}<Chip selected onclick={() => { f.tag = ''; void load() }}>Tags: {f.tag} ✕</Chip>{/if}
      {#if f.bpmMin || f.bpmMax}<Chip selected onclick={() => { f.bpmMin = ''; f.bpmMax = ''; void load() }}>BPM {f.bpmMin || '…'}–{f.bpmMax || '…'} ✕</Chip>{/if}
      {#if f.energyMin || f.energyMax}<Chip selected onclick={() => { f.energyMin = ''; f.energyMax = ''; void load() }}>Energy {f.energyMin || '…'}–{f.energyMax || '…'} ✕</Chip>{/if}
      {#if f.keys.length}<Chip selected onclick={() => { f.keys = []; void load() }}>Key {f.keys.join(', ')} ✕</Chip>{/if}
    </div>
  {/if}

  {#if stats}
    <div class="summary">
      {stats.songs.toLocaleString()} songs across {stats.devices} {stats.devices === 1 ? 'device' : 'devices'}
      {#if stats.analysed !== null}· {stats.analysed.toLocaleString()} analysed{/if}
      {#if stats.waiting}· <span class="accent">{stats.waiting} waiting for analysis</span>{/if}
    </div>
    {#if android && kept.size}
      <button class="amp-btn" style="min-height:48px" onclick={() => previewFiles([...kept], 'Offline music')}>Free up space…</button>
    {/if}
    {#if stats.songs}<PlayAllBar query={libSearch.q} getIds={matchingIds} onerror={say} />
      {#if !picking}<div class="bulk"><button class="amp-btn small" onclick={() => startPicking()}>Select songs…</button>
        <span class="dim">Skip, add to a playlist or analyse many songs at once. Tip: right-click or long-press a song.</span></div>{/if}
    {/if}
  {/if}

  {#if didYouMean && libSearch.q}
    <div class="summary">Showing results for <b class="accent">{didYouMean}</b></div>
  {/if}

  {#if status === 'missing'}
    <div class="empty"><b>The Library engine isn't in this build yet.</b><span>Songs show up here once it lands.</span></div>
  {:else if status === 'error'}
    <div class="empty error"><b>Couldn't load the library.</b><span>{problem}</span><button onclick={load}>Try again</button></div>
  {:else if status === 'ready' && !shown.length && nextOffset >= total}
    <div class="empty"><b>{libSearch.q ? `Nothing matches “${libSearch.q}”.` : 'No music yet.'}</b>
      <span>{libSearch.q ? 'Try a shorter search.' : setupShown ? 'Use Add a music folder above to start.' : 'Point AMP Verse at the folder where your music lives.'}</span>
      {#if !libSearch.q && !setupShown}<button class="amp-btn primary" onclick={() => (addingFolder = true)}>+ Add music folder</button>{/if}</div>
  {:else}
    <div class="table-wrap" aria-busy={status === 'loading'}>
      <table data-part="song-table">
        <thead><tr>
          <th class="first">Title</th>
          {#each COLS as c (c.name)}<th title={c.about}><span class="full">{c.name}</span><span class="short" aria-hidden="true">{c.short}</span></th>{/each}
          <th class="menu-col"><button class="help" onclick={() => (colsHelp = true)} aria-label="What the columns mean" title="What the columns mean">?</button></th>
        </tr></thead>
        <tbody>
          {#each opened ? shown : shown.slice(0, FIRST_ROWS) as s (s.id)}
            <tr class={{ selected: s.id === selected?.id && !picking && pane === 'song', picked: picked.has(s.id) }} draggable="true" ondragstart={e => dragSong(e, s)} aria-selected={picking ? picked.has(s.id) : undefined}
              onclick={() => rowClick(s)} onpointerdown={() => rowDown(s.id)} onpointerup={rowUp} onpointerleave={rowUp} onpointercancel={rowUp}
              oncontextmenu={e => { if (!picking) { e.preventDefault(); startPicking(s.id) } }}>
              <td class="first">
                <div class="song">
                  {#if picking}<span class={['tick', picked.has(s.id) && 'on']} aria-hidden="true">{picked.has(s.id) ? '✓' : ''}</span>{/if}
                  <span class="art" style:background={art(s)}></span>
                  <div><div class="title">{s.title}</div><div class="artist">{s.artist}{#if badges.has(s.id)}<span class="xfer"> · Backed up</span>{/if}{#if getting[s.id]}<span class="xfer"> · Saving {pctOf(s.id)}%</span>{:else if kept.has(s.id)}<span class="xfer"> · On this device</span>{:else if s.id in sending}<span class="xfer"> · Sending {sending[s.id]}%</span>{/if}</div></div>
                </div>
              </td>
              <td class="likecol" onclick={e => e.stopPropagation()}>
                <button class="like" class:on={likes.has(s.id)} aria-pressed={likes.has(s.id)} aria-label="{likes.has(s.id) ? 'Unlike' : 'Like'} {s.title}" disabled={likes.busy} onclick={() => run(likes.toggle(s.id))}>♥</button>
              </td>
              <td><div class="on">{#each s.on as d}<span title={d}>{deviceShort(d)}</span>{/each}</div></td>
              <td class="soft">{s.bpm ? Math.round(s.bpm) : '—'}</td>
              <td class="soft">{s.key ?? '—'}</td>
              <td>{#if s.energy == null}<span class="dim">—</span>{:else}<Energy5 value={s.energy} />{/if}</td>
              <td><RatingChip rating={s.rating} /></td>
              <td class="an"><AnalysisMark state={s.analysis} label /></td>
              <td class="menu-col" onclick={e => e.stopPropagation()}>
                <span class="rowacts">{#if target.id}<button class="add" aria-label="Add {s.title} to the playlist" title="Add to the playlist" onclick={() => addToTarget(s)}>+</button>{/if}
                <MenuButton label="Options for {s.title}" title={s.title} subtitle={subtitle(s)}
                  swatch={art(s)} items={() => songItems(s)} size={36} tone="ghost" /></span>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
      {#if opened && nextOffset < total}{#key nextOffset}<div class="more" use:nearEnd>{loadingMore ? 'Loading more…' : `Showing ${songs.length.toLocaleString()} of ${total.toLocaleString()}`}{#if !loadingMore} · <button class="link" onclick={() => more()}>Load more</button>{/if}</div>{/key}{/if}
    </div>
  {/if}
  {#if picking}
    <div class="pickbar" role="toolbar" aria-label="{picked.size} songs picked">
      <span class="count">{picked.size.toLocaleString()} picked</span>
      <button class="amp-btn small" onclick={selectAll}>All</button>
      <button class="amp-btn small" disabled={!picked.size} onclick={() => openPicker([...picked])}>Add to playlist…</button>
      <button class="amp-btn small" disabled={!picked.size} onclick={() => { for (const id of picked) if (!skips.has(id)) skips.toggle(id); say(`${picked.size.toLocaleString()} songs are skipped in Play all and Shuffle`) }}>Skip</button>
      <button class="amp-btn small" disabled={!picked.size} onclick={() => { for (const id of picked) if (skips.has(id)) skips.toggle(id); say(`${picked.size.toLocaleString()} songs play in Play all and Shuffle again`) }}>Don't skip</button>
      {#if [...picked].some(isServer)}<button class="amp-btn small" onclick={() => keepOffline([...picked])}>Keep on this device</button>{/if}
      {#if canSend && [...picked].some(id => !isServer(id))}<button class="amp-btn small" onclick={() => sendToServer([...picked])}>Send to server</button>{/if}
      <button class="amp-btn small" disabled={!picked.size} onclick={analysePicked}>Analyse</button>
      {#if bulkActions.length}<MenuButton label="More actions for selected songs" title="Selected songs" items={bulkActions} />{/if}
      <button class="amp-btn small" onclick={stopPicking}>Done</button>
    </div>
  {/if}
  {#if toast}<div class="toast" data-part="toast" role="status">{toast}</div>{/if}
</main>

<Dialog open={cleanup !== null} title="Free up space" onclose={cancelPreview}>
  {#if cleanup}
    <p>{cleanup.title}</p>
    <p role="status">{cleanup.checking ? 'Checking the original on your server…' : cleanup.files.length ? 'Backed up' : 'No verified copies'} · {cleanup.files.length} verified · {(cleanup.files.reduce((n, f) => n + f.bytes, 0) / 1048576).toFixed(1)} MB</p>
    {#if cleanup.skipped}<p>{cleanup.skipped} kept on this phone. An exact server copy could not be verified.</p>{/if}
    {#if cleanup.files.length}<p>Remove verified copies from this phone only. Streaming requires a server connection. Download again before travelling.</p>{/if}
    {#if cleanup.error}<p role="alert">{cleanup.error}</p>{/if}
  {/if}
  {#snippet actions()}
    <button class="amp-btn" disabled={releaseBusy} onclick={cancelPreview}>Close</button>
    {#if cleanup && !cleanup.checking && cleanup.files.length && !cleanup.error}
      <HoldButton label="Hold to remove" done="Checking…" onconfirm={releaseLocal} />
    {/if}
  {/snippet}
</Dialog>
<AddFolderDialog open={addingFolder} onclose={() => (addingFolder = false)} onadded={() => { void load(); say('Folder added and scanned') }} />

<Dialog open={pickFor !== null} title="Add to playlist" onclose={() => (pickFor = null)}>
  <p class="amp-help">{pickFor?.title}</p>
  {#if lists.length}
    <ul class="pick">
      {#each lists as l (l.id)}<li><button onclick={() => addTo(l.id, l.name)}>{l.name}</button></li>{/each}
    </ul>
  {:else}<p class="amp-help">No playlists yet. Make one here.</p>{/if}
  <div class="newrow">
    <input class="amp-field" placeholder="New playlist name" bind:value={newList} onkeydown={e => e.key === 'Enter' && addToNew()} />
    <button class="amp-btn primary" disabled={!newList.trim()} onclick={addToNew}>Create and add</button>
  </div>
</Dialog>


{#if status === 'ready' && (pane === 'target' || !selected)}
  <aside class="target" aria-label="Adding to">
    {#if selected}<div class="panes" role="tablist"><button role="tab" aria-selected="true" class="on">Adding to</button><button role="tab" aria-selected="false" onclick={() => (pane = 'song')}>Song</button></div>{/if}
    <MiniEditor />
  </aside>
{:else if selected && status === 'ready'}
  {#if sheet}<button class="scrim" aria-label="Close song details" onclick={() => (sheet = false)}></button>{/if}
  <aside data-part="detail" aria-label="Selected song" class:open={sheet}>
    <div class="panes" role="tablist"><button role="tab" aria-selected="false" onclick={() => (pane = 'target')}>Adding to</button><button role="tab" aria-selected="true" class="on">Song</button></div>
    <button class="amp-btn small closer" onclick={() => (sheet = false)}>Close</button>
    <div class="head">
      <span class="big-art" style:background={art(selected)}></span>
      <div class="names"><div class="big-title amp-display">{selected.title}</div><div class="artist">{subtitle(selected)}</div></div>
      <button class="amp-btn pp" aria-label={isCurrent(selected) && player.status === 'playing' ? 'Pause' : `Play ${selected.title}`} onclick={() => playPause(selected!)}>
        <Icon name={isCurrent(selected) && player.status === 'playing' ? 'pause' : 'play'} size={20} /></button>
      {#if selected.id.startsWith('server:')}<MenuButton label="Options for {selected.title}" title={selected.title} subtitle={subtitle(selected)}
        swatch={art(selected)} items={() => songItems(selected)} size={44} />{/if}
    </div>
    {#if !selected.id.startsWith('server:')}
      {#key selected.id}<SongEditor row={selected} retry={()=>retryAnalysis(selected!.id)} more={()=>songItems(selected!)} />{/key}
    {/if}
    {#if retry && retry.state !== 'failed' && retry.state !== 'stale'}
      <div class="retrybox" role="status">{retry.text}</div>
    {:else if selected.analysis === 'failed' || retry?.state === 'failed' || retry?.state === 'stale'}
      {@const why = (selected as SongRow & { analysis_error?: string | null }).analysis_error}
      <div class="failbox" role="status">
        <b>{retry?.state === 'stale' ? 'Waiting for an update' : 'Analysis failed'}</b>
        <span>{retry?.text || why || 'No reason was recorded for the previous attempt.'}</span>
        {#if selected.id.startsWith('server:')}<button class="amp-btn small" onclick={() => retryAnalysis(selected!.id)}>Try again</button>{/if}
      </div>
    {/if}
    <div class="wave-box">
      <span class="note">{selected.analysis === 'waiting' ? 'Waveform and sections appear after analysis.' : 'Waveform loads with the Player engine.'}</span>
    </div>
    {#if selected.cues}
      <div class="pads" aria-label="{selected.cues} cues">
        {#each { length: Math.min(8, selected.cues) } as _, i}<span style:background={padColors[i]}>{i + 1}</span>{/each}
      </div>
    {/if}
    <PartnerDiff song={selected.id} onimported={() => load()} {say} />
    <div>
      <div class="amp-label where">Where it is</div>
      <div class="places">{#each selected.on as d}<div><span>{d}</span></div>{/each}</div>
    </div>
  </aside>
{/if}

<Dialog open={colsHelp} title="What the columns mean" onclose={() => (colsHelp = false)} width={520}>
  <dl class="legend">
    {#each COLS as c (c.name)}<dt>{c.name}</dt><dd>{c.about}</dd>{/each}
  </dl>
  <div class="marks" aria-label="Analysis marks">
    <AnalysisMark state="waiting" label /><AnalysisMark state="running" label /><AnalysisMark state="done" label /><AnalysisMark state="failed" label />
  </div>
  {#snippet actions()}<button class="amp-btn primary" onclick={() => (colsHelp = false)}>Got it</button>{/snippet}
</Dialog>

<Dialog open={filterOpen} title="Filter songs" onclose={() => (filterOpen = false)}>
  <fieldset class="fset"><legend>Show music from</legend>
    {#each devices as d (d)}<label class="fopt"><input type="radio" name="f-device" checked={device === d} onchange={() => setFilter({ device: d })} /> {d}</label>{/each}
  </fieldset>
  <div class="fgrid">
    <label class="ffield"><span>Genre</span><input class="amp-field" bind:value={f.genre} oninput={applyMore} placeholder="House, Techno…" /></label>
    <label class="ffield"><span>Tags</span><input class="amp-field" bind:value={f.tag} oninput={applyMore} placeholder="Album, year, comment…" /></label>
    <fieldset class="frange"><legend>BPM</legend>
      <input class="amp-field" inputmode="decimal" aria-label="BPM from" placeholder="from" bind:value={f.bpmMin} oninput={applyMore} />
      <span aria-hidden="true">–</span>
      <input class="amp-field" inputmode="decimal" aria-label="BPM to" placeholder="to" bind:value={f.bpmMax} oninput={applyMore} /></fieldset>
    <fieldset class="frange"><legend>Energy (1–10)</legend>
      <input class="amp-field" inputmode="numeric" aria-label="Energy from" placeholder="from" bind:value={f.energyMin} oninput={applyMore} />
      <span aria-hidden="true">–</span>
      <input class="amp-field" inputmode="numeric" aria-label="Energy to" placeholder="to" bind:value={f.energyMax} oninput={applyMore} /></fieldset>
  </div>
  <fieldset class="fset"><legend>Key</legend>
    <div class="keys">{#each CAMELOT as k (k)}<button type="button" class="key" aria-pressed={f.keys.includes(k)} onclick={() => { toggleKey(k); applyMore() }}>{k}</button>{/each}</div>
  </fieldset>
  <fieldset class="fset"><legend>Analysis</legend>
    {#each ANALYSIS_FILTERS as a (a.id)}<label class="fopt"><input type="radio" name="f-analysis" checked={analysisFilter === a.id} onchange={() => setFilter({ analysis: a.id })} /> {a.name}</label>{/each}
  </fieldset>
  {#snippet actions()}
    {#if filtersOn}<button class="amp-btn" onclick={() => { f = { ...NO_MORE }; setFilter({ device: 'All devices', analysis: 'any' }) }}>Clear filters</button>{/if}
    <button class="amp-btn primary" onclick={() => (filterOpen = false)}>Done</button>
  {/snippet}
</Dialog>

<style>
  .like { width: 28px; height: 28px; border: 0; background: none; color: var(--amp-edge-strong); font-size: 16px; cursor: pointer; padding: 0; }
  .like.on { color: var(--amp-accent-pink); }
  main { flex: 999 1 560px; min-width: 0; padding: 20px 24px; display: flex; flex-direction: column; gap: 14px; }
  .song-search { display: flex; flex: 1 1 240px; min-width: 0; }
  .song-search :global(label) { min-width: 0; }
  .bar { display: flex; flex-wrap: wrap; gap: 10px; align-items: center; }
  .filter-btn { position: relative; display: inline-flex; }
  .fcount { position: absolute; top: -4px; right: -4px; min-width: 18px; height: 18px; padding: 0 4px; border-radius: 999px; background: var(--amp-accent); color: var(--amp-on-accent); font-size: 11px; font-weight: 800; display: grid; place-items: center; pointer-events: none; }
  .fgrid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px; margin-bottom: 12px; }
  .ffield { display: flex; flex-direction: column; gap: 4px; font-weight: 700; font-size: 13px; }
  .frange { border: 0; margin: 0; padding: 0; display: flex; align-items: center; gap: 6px; }
  .frange legend { font-weight: 700; font-size: 13px; margin-bottom: 4px; }
  .frange input { width: 100%; min-width: 0; }
  .keys { display: grid; grid-template-columns: repeat(6, minmax(0, 1fr)); gap: 4px; }
  .key { min-height: 36px; border-radius: 8px; border: 1px solid var(--amp-border); background: transparent; color: var(--amp-text-soft); font: inherit; font-size: 13px; cursor: pointer; }
  .key[aria-pressed='true'] { background: var(--amp-accent); border-color: var(--amp-accent); color: var(--amp-on-accent); font-weight: 700; }
  @media (max-width: 420px) { .fgrid { grid-template-columns: 1fr; } }
  .fset { border: 0; margin: 0 0 12px; padding: 0; display: flex; flex-direction: column; gap: 4px; }
  .fset legend { font-weight: 700; margin-bottom: 4px; }
  .fopt { display: flex; align-items: center; gap: 10px; min-height: 40px; }
  .fopt input { width: 18px; height: 18px; accent-color: var(--amp-accent); }
  .link { border: 0; background: none; padding: 0; color: var(--amp-accent); font: inherit; cursor: pointer; text-decoration: underline; }
  .chips { display: flex; flex-wrap: wrap; gap: 8px; }
  .summary { font-size: 13px; color: var(--amp-text-muted); }
  .accent { color: var(--amp-accent); }
  .table-wrap { overflow-x: auto; background: var(--amp-panel); border-radius: var(--amp-radius-lg); }
  table { width: 100%; min-width: 720px; border-collapse: collapse; font-size: 14px; }
  th { text-align: left; color: var(--amp-text-dim); font: var(--amp-label); letter-spacing: var(--amp-label-spacing); text-transform: uppercase; padding: 12px 0; }
  th.first, td.first { padding-left: 14px; }
  td { padding: 9px 0; }
  .menu-col { width: 52px; padding-right: 10px; }
  tr { cursor: default; }
  /* Thousands of rows: let the browser skip laying out the ones off screen. */
  tbody tr { content-visibility: auto; contain-intrinsic-size: auto 56px; }
  tbody tr:hover { background: var(--amp-raised-low); }
  tr.selected { background: var(--amp-selected); box-shadow: inset 3px 0 0 var(--amp-accent); }
  .song { display: flex; gap: 12px; align-items: center; }
  .art { width: 36px; height: 36px; border-radius: 6px; flex: none; }
  .title { font-weight: 600; }
  .artist { color: var(--amp-text-muted); font-size: 13px; }
  .xfer { color: var(--amp-accent); }
  .soft { color: var(--amp-text-soft); }
  .on { display: flex; gap: 4px; }
  .on span { font-size: 11px; font-weight: 700; padding: 3px 6px; border-radius: 5px; background: var(--amp-raised); color: var(--amp-text-soft); }
  .more { padding: 12px 14px; color: var(--amp-text-dim); font-size: 13px; }
  .empty { background: var(--amp-panel); border-radius: var(--amp-radius-lg); padding: 40px 24px; display: flex; flex-direction: column; gap: 6px; align-items: flex-start; }
  .empty span { color: var(--amp-text-muted); }
  .empty.error b { color: var(--amp-danger-soft); }
  .empty button { margin-top: 8px; border: 0; border-radius: var(--amp-radius); background: var(--amp-raised); color: var(--amp-text); padding: 8px 14px; font: 600 14px var(--amp-font); cursor: pointer; }
  .sr { position: absolute; left: -9999px; }

  aside.target { flex: 1 1 320px; max-width: 380px; background: var(--amp-panel); padding: 22px; display: flex; flex-direction: column; gap: 14px; }
  .panes { display: flex; gap: 4px; border-bottom: 1px solid var(--amp-line); }
  .panes button { padding: 8px 12px; border: 0; background: none; color: var(--amp-text-muted); font: 600 14px var(--amp-font); cursor: pointer; border-bottom: 3px solid transparent; margin-bottom: -1px; }
  .panes button.on { color: var(--amp-accent); border-bottom-color: var(--amp-accent); }
  .rowacts { display: inline-flex; align-items: center; gap: 4px; }
  .add { width: 30px; height: 30px; border-radius: 8px; border: 1px solid var(--amp-border); background: none; color: var(--amp-text); font-size: 17px; line-height: 1; cursor: pointer; }
  .add:hover { border-color: var(--amp-accent); color: var(--amp-accent); }
  aside { flex: 1 1 370px; max-width: 600px; min-width:0; background: var(--amp-panel); padding: 22px; display: flex; flex-direction: column; gap: 16px; }
  .head { display: flex; gap: 14px; align-items: center; }
  .big-art { width: 64px; height: 64px; border-radius: var(--amp-radius-md); flex: none; }
  .names { flex: 1; min-width: 0; }
  .names .artist { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .big-title { font-size: 20px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .retrybox { padding: 12px; border: 1px solid var(--amp-accent); border-radius: var(--amp-radius-md); }
  .failbox { display: flex; flex-direction: column; align-items: flex-start; gap: 6px; padding: 12px; border-radius: var(--amp-radius-md); background: color-mix(in srgb, var(--amp-danger, #e0473c) 12%, transparent); border: 1px solid color-mix(in srgb, var(--amp-danger, #e0473c) 40%, transparent); font-size: 13px; }
  .failbox b { color: var(--amp-danger, #e0473c); }
  .failbox span { color: var(--amp-text-soft); }
  .wave-box { background: var(--amp-field); border-radius: var(--amp-radius-md); padding: 12px; min-height: 120px; display: flex; align-items: center; justify-content: center; }
  .note { color: var(--amp-text-dim); font-size: 13px; text-align: center; }
  .pads { display: flex; flex-wrap: wrap; gap: 6px; }
  .pads span { width: 30px; height: 30px; border-radius: var(--amp-radius-sm); display: flex; align-items: center; justify-content: center; font-weight: 700; font-size: 13px; color: var(--amp-bg); }
  .where { margin-bottom: 8px; }
  .places { display: flex; flex-direction: column; gap: 6px; font-size: 13px; }
  .dim { color: var(--amp-text-dim); }
  .toast {
    position: fixed; left: 50%; bottom: calc(96px + var(--amp-safe-bottom, 0px)); transform: translateX(-50%); z-index: 80; padding: 10px 16px;
    border-radius: var(--amp-radius); background: var(--amp-raised); color: var(--amp-text); box-shadow: var(--amp-shadow-menu);
    font-size: 14px; animation: rise var(--amp-dur) var(--amp-ease-out);
  }
  @keyframes rise { from { opacity: 0; transform: translate(-50%, 8px) } }
  @keyframes up { from { transform: translateY(24px); opacity: 0 } }
  .pick { list-style: none; margin: 0; padding: 0; max-height: 260px; overflow: auto; }
  .pick button { width: 100%; text-align: left; padding: 10px 12px; border: 0; border-radius: var(--amp-radius); background: none; color: var(--amp-text); font: 600 15px var(--amp-font); cursor: pointer; }
  .pick button:hover { background: var(--amp-raised-low); }
  .newrow { display: flex; gap: 8px; }
  .closer, .scrim { display: none; }
  /* Phones: title and ☰ only; the list takes the whole width and a tapped song's details open as a sheet. */
  /* Phones show one small diamond per song instead of the Analysis column: orange while it waits, blue once received. */
  /* Skip switch: on = this song is left out of Play all and Shuffle. */
  .skipcol { width: 52px; }
  .bulk { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; font-size: 13px; }
  tr:has(:global(.skip.on)) .title, tr:has(:global(.skip.on)) .artist { opacity: .55; }
  .short { display: none; }
  .help { width: 26px; height: 26px; border-radius: 50%; border: 1px solid var(--amp-border); background: none; color: var(--amp-text-soft); font: 800 13px var(--amp-font); cursor: pointer; }
  .help:hover { color: var(--amp-text); border-color: var(--amp-accent); }
  .legend { display: grid; grid-template-columns: auto 1fr; gap: 8px 14px; margin: 0; }
  .legend dt { font-weight: 700; }
  .legend dd { margin: 0; color: var(--amp-text-soft); }
  .marks { display: flex; flex-direction: column; gap: 6px; margin-top: 4px; }
  .pp { width: 44px; height: 44px; padding: 0; display: grid; place-items: center; border-radius: 22px; flex: none; }
  .tick { width: 22px; height: 22px; flex: none; border-radius: 50%; border: 2px solid var(--amp-border); display: grid; place-items: center; font-size: 13px; font-weight: 800; color: var(--amp-on-accent); }
  .tick.on { background: var(--amp-accent); border-color: var(--amp-accent); }
  tr.picked { background: var(--amp-selected); }
  tbody tr { -webkit-touch-callout: none; user-select: none; }
  .pickbar {
    position: fixed; left: 50%; transform: translateX(-50%); bottom: calc(var(--amp-phone-bar) + 10px); z-index: 70;
    display: flex; flex-wrap: wrap; align-items: center; justify-content: center; gap: 6px; width: max-content; max-width: calc(100vw - 20px);
    padding: 8px 10px; border-radius: var(--amp-radius-lg); background: var(--amp-raised); box-shadow: var(--amp-shadow-menu); animation: rise var(--amp-dur) var(--amp-ease-out);
  }
  .pickbar .count { font-weight: 700; padding: 0 6px; }
  @media (max-width: 720px) {
    main { flex: 1 1 100%; padding: 12px; }
    aside, aside.target { display: none; }
    /* The sheet stops above the player bar, so nothing in it is hidden behind the bar. */
    aside.open {
      display: flex; position: fixed; left: 0; right: 0; bottom: var(--amp-phone-bar); z-index: 60; max-width: none;
      max-height: calc(100dvh - var(--amp-phone-bar) - 72px); overflow: auto; overscroll-behavior: contain;
      padding: 16px; border-radius: var(--amp-radius-lg) var(--amp-radius-lg) 0 0;
      box-shadow: var(--amp-shadow-menu); animation: up var(--amp-dur) var(--amp-ease-out);
    }
    .closer { display: inline-flex; align-self: flex-end; }
    .scrim { display: block; position: fixed; inset: 0; z-index: 59; border: 0; background: var(--amp-scrim); backdrop-filter: blur(var(--amp-focus-blur)) brightness(.75); -webkit-backdrop-filter: blur(var(--amp-focus-blur)) brightness(.75); }
    table { min-width: 0; }
    /* Phone: title, skip and the menu. */
    th:nth-child(n+3):nth-child(-n+7), td:nth-child(n+3):nth-child(-n+7) { display: none; }
    /* Phone: Title, Skip, Analysis (icon only), menu; short header names. */
    .full { display: none; }
    .short { display: inline; }
    td.an :global(.lbl) { display: none; }
  }
</style>
