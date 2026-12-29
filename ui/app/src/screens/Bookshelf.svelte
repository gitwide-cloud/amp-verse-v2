<script lang="ts">
  import Share from '../components/icq/Share.svelte'
  let { textOnly = false }: { textOnly?: boolean } = $props()
  import BookNotes from '../components/BookNotes.svelte'
  import MeBadge from '../components/MeBadge.svelte'
  import '@fontsource/libre-baskerville/400.css'
  import '@fontsource/libre-baskerville/700.css'
  import { coverBackground } from '../lib/shelfCovers'
  import Shelf from '../components/bookshelf/Shelf.svelte'
  import ResumePlayback from '../components/ResumePlayback.svelte'
  // Bookshelf add-on (issue 143): audiobooks, trainings and speeches. Plays through the Player,
  // remembers where you stopped, and once transcribed you can read along, search and export.
  // Each part lights up as the engine gains it; until then the screen says what's coming.
  import { onMount } from 'svelte'
  import { isAndroidApp } from '../lib/safe-area'
  import { Chip, Dialog, HoldButton, Icon, MenuButton, SearchField, type MenuItem } from '@amp/kit'
  import { call, listen, EngineError } from '../lib/engine'
  import { clock, player } from '../lib/player.svelte'
  import AddFolderDialog from '../components/AddFolderDialog.svelte'

  type Kind = 'audiobook' | 'training' | 'speech' | 'tts'
  type Script = 'none' | 'queued' | 'running' | 'done' | 'aligned' | 'failed'
  interface Book {
    here?: boolean, offline?: 'none' | 'downloading' | 'done' | 'failed', size?: number
    /** Issue 360: where and when it was last played, e.g. "Pixel" and a Unix time (Bookshelf engine, see the Codex spec). */
    last_device?: string | null,
    id: string, title: string, author: string | null, narrator: string | null, series: string | null, series_index: number | null,
    kind: Kind, cover: string | null, duration: number, position: number, finished: boolean, last_played: number | null,
    chapters: number, transcript: Script, files: number, locked: boolean, speed?: number
  }
  interface Chapter { index: number, title: string, start: number, end: number }
  interface Bookmark { id: string, at: number, note: string, quote: string, created: number }
  interface Job { job: string, id: string, state: 'queued' | 'running' | 'done' | 'failed' | 'cancelled', done: number, total: number }
  interface Segment { start: number, end: number, text: string }
  interface Hit { book: string, at: number, text: string, kind: 'transcript' | 'note' | 'chapter' }

  const KINDS: { id: Kind | 'all' | 'finished', name: string }[] = [
    { id: 'all', name: 'All' }, { id: 'audiobook', name: 'Audiobooks' }, { id: 'training', name: 'Trainings' },
    { id: 'speech', name: 'Speeches' }, { id: 'tts', name: 'Computer voice' }, { id: 'finished', name: 'Finished' },
  ]
  const KIND_NAME: Record<Kind, string> = { audiobook: 'Audiobook', training: 'Training', speech: 'Speech', tts: 'Computer voice' }

  let books: Book[] = $state([])
  let status: 'loading' | 'ready' | 'missing' | 'error' = $state('loading')
  let problem = $state('')
  let filter: (typeof KINDS)[number]['id'] = $state('all')
  let query = $state('')
  let hits: Hit[] = $state([])
  let note = $state('')
  let adding = $state(false)

  // What Bookshelf is doing in the background: the folder scan, and the transcribing queue.
  let scan: { state: string, found: number } | null = $state(null)
  let jobs: Job[] = $state([])
  async function loadJobs() { try { jobs = await call<Job[]>('bookshelf', 'jobs', {}) } catch { jobs = [] } }
  const running = $derived(jobs.find(j => j.state === 'running') ?? null)
  const waiting = $derived(jobs.filter(j => j.state === 'queued').length)
  const failedJobs = $derived(jobs.filter(j => j.state === 'failed').length)
  async function cancelJob(j: Job) { try { await call('bookshelf', 'cancel', { job: j.job }); void loadJobs() } catch (e) { note = (e as Error).message } }
  // Transcribe every book that isn't yet, oldest first; the engine works through them one at a time.
  const untranscribed = $derived(books.filter(b => !b.locked && (b.transcript === 'none' || b.transcript === 'failed')))
  let queueing = $state(false)
  const searchable = $derived(books.filter(b => b.transcript === 'done' || b.transcript === 'aligned').length)
  async function transcribeAll() {
    queueing = true
    let n = 0
    for (const b of untranscribed) { try { await call('bookshelf', 'transcribe', { id: b.id }); n++ } catch (e) { note = (e as Error).message; break } }
    queueing = false; dialog = null
    if (n) note = `${n.toLocaleString()} ${n === 1 ? 'book is' : 'books are'} waiting to be transcribed. They're done one at a time, in the background.`
    void loadJobs(); void load()
  }

  // Books on your AMP Verse server (issue 209): stream them, or download them to this device for offline.
  interface ServerBook extends Book { offline: 'none' | 'downloading' | 'done' | 'failed', size?: number, got?: number }
  interface ShelfPage { name: string, books: ServerBook[], total?: number, next?: number | null, syncing?: boolean }
  let server = $state<ShelfPage | null>(null)
  let serverRequest = 0
  let loadedSearch = ''
  let loadingMore = $state(false)
  let pollShelf: ReturnType<typeof setTimeout> | undefined
  function gridStatus() { return textOnly || showAll ? bstatus : 'any' }
  function serverPage(offset: number, search = query.trim() || ((textOnly || showAll) ? bq.trim() : ''), kind: string = filter) {
    return call<ShelfPage | null>('bookshelf', 'server_list', { offset, limit: PAGE, query: search, kind, status: gridStatus(), exclude_local: true })
  }
  let serverState: 'none' | 'loading' | 'ready' | 'unpaired' | 'soon' | 'lost' = $state('none')
  let serverWhy = $state('')
  function loadServer() { return readServer(0) }
  async function readServer(offset: number) {
    const request = ++serverRequest
    clearTimeout(pollShelf)
    loadingMore = offset > 0
    if (!server) serverState = 'loading'
    try {
      const r = await serverPage(offset)
      if (request !== serverRequest || stopped) return
      if (!r) {
        server = null
        // A standalone server already shows its own shelf locally.
        const status = await call<{ host: boolean, paired: boolean }>('server', 'remote_status', {})
        if (request !== serverRequest || stopped) return
        if (status.host) serverState = 'none'
        else if (!status.paired) serverState = 'unpaired'
        else {
          serverWhy = 'The paired server returned no shelf. Check that Bookshelf is enabled on the server.'
          serverState = 'lost'
        }
        return
      }
      if (r.syncing) pollShelf = setTimeout(loadServer, 2000)
      if (offset && server) {
        const seen = new Set(server.books.map(b => b.id))
        r.books = [...server.books, ...r.books.filter(b => !seen.has(b.id))]
      }
      loadedSearch = previousSearch
      server = r
      serverState = r.syncing && !r.books.length ? 'loading' : 'ready'
    } catch (e) {
      if (request !== serverRequest || stopped) return
      if (server && loadedSearch === previousSearch && e instanceof EngineError && e.code === 'timeout') {
        serverState = 'ready'
        note = 'Showing saved books. Refresh timed out.'
        return
      }
      server = null
      serverWhy = e instanceof Error && e.message ? e.message : ''
      if (e instanceof EngineError && e.code === 'denied' && serverWhy.includes('library.read')) {
        const remote = await call<{host:boolean, paired:boolean}>('server', 'remote_status', {}).catch(() => null)
        if (request !== serverRequest || stopped) return
        if (remote && !remote.paired) {
          serverState = remote.host ? 'none' : 'unpaired'
          return
        }
        serverWhy = 'In Manage add-ons, open Bookshelf and turn on Read your music library.'
      }
      serverState = e instanceof EngineError && e.code === 'not_implemented' ? 'soon' : 'lost'
    } finally { if (request === serverRequest) loadingMore = false }
  }
  async function moreServerBooks() {
    if (server && serverShown.length <= serverVisible && server.next != null) await readServer(server.next)
    serverVisible += PAGE
  }
  const localIds = $derived(new Set(books.map(b => b.id)))
  const serverNew = $derived(server ? server.books.filter(b => !b.locked && !localIds.has(b.id)) : [])
  async function download(b: ServerBook) {
    try { await call('bookshelf', 'download', { id: b.id }); setOffline(b.id, { offline: 'downloading', got: 0 }) }
    catch (e) { note = notYet(e) ? soon('Downloading books for offline') : (e as Error).message }
  }
  async function downloadAll() {
    const batch = [...serverNew]
    let next = server?.next
    const request = serverRequest
    try {
      while (next != null) {
        const r = await serverPage(next)
        if (!r || stopped || request !== serverRequest || (r.next != null && r.next <= next)) return
        batch.push(...r.books)
        next = r.next
      }
      for (const b of batch) {
        if (stopped || request !== serverRequest) break
        if (!localIds.has(b.id) && !b.locked && (b.offline === 'none' || b.offline === 'failed')) await download(b)
      }
    } catch (e) { note = (e as Error).message }
  }
  async function streamBook(b: ServerBook) {
    if (b.cover) player.remember({ id: 'book:' + b.id, kind: 'book', title: b.title, artist: b.author ?? '', art: b.cover })
    try { await call('bookshelf', 'play', { id: b.id, from_server: true }) }
    catch (e) { note = notYet(e) ? soon('Playing books from your server') : (e as Error).message }
  }
  function setOffline(id: string, patch: Partial<ServerBook>) {
    if (server) server = { ...server, books: server.books.map(b => (b.id === id ? { ...b, ...patch } : b)) }
  }
  const mb = (n?: number) => n ? (n >= 1e9 ? `${(n / 1e9).toFixed(1)} GB` : `${Math.round(n / 1e6)} MB`) : ''

  // Sorting, and volumes of one series shown as one card.
  type Sort = 'recent' | 'added' | 'title' | 'author' | 'series'
  const SORTS: { id: Sort, name: string }[] = [
    { id: 'recent', name: 'Continue listening first' }, { id: 'added', name: 'Recently added' },
    { id: 'title', name: 'Title' }, { id: 'author', name: 'Author' }, { id: 'series', name: 'Series' },
  ]
  let sort: Sort = $state((() => { try { return (localStorage.getItem('amp.shelf.sort') as Sort) || 'added' } catch { return 'added' } })())
  let grouped = $state((() => { try { return localStorage.getItem('amp.shelf.group') !== '0' } catch { return true } })())
  $effect(() => { try { localStorage.setItem('amp.shelf.sort', sort); localStorage.setItem('amp.shelf.group', grouped ? '1' : '0') } catch { /* private mode */ } })
  let openSeries: string | null = $state(null)
  // A book's series: its tag, or its title without "Volume 3", "Vol. 3", "Book 3", "Part 3" or a trailing number.
  const VOL = /[\s,:\-–]*(?:\(|\[)?\s*(?:vol(?:ume)?\.?|book|part|#|no\.?)\s*(\d+(?:\.\d+)?)\s*(?:\)|\])?.*$|\s+(\d+(?:\.\d+)?)\s*$/i
  const seriesOf = (b: Book) => b.series?.trim() || (VOL.test(b.title) ? b.title.replace(VOL, '').trim() : null) || null
  const indexOf = (b: Book) => { if (b.series_index != null) return b.series_index; const m = b.title.match(VOL); return m ? Number(m[1] ?? m[2]) : null }
  const added = (b: Book) => (b as Book & { added?: number }).added ?? 0
  const byTitleText = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' })
  const byTitle = (a: Book, b: Book) => byTitleText.compare(a.title, b.title)
  const inSeries = (a: Book, b: Book) => (indexOf(a) ?? 1e9) - (indexOf(b) ?? 1e9) || byTitle(a, b)
  function ordered<T extends Book>(list: T[], order: Sort = sort): T[] {
    const l = [...list]
    if (order === 'added') return l.sort((a, b) => added(b) - added(a) || byTitle(a, b))
    if (order === 'title') return l.sort(byTitle)
    if (order === 'author') return l.sort((a, b) => (a.author ?? '\uffff').localeCompare(b.author ?? '\uffff') || byTitle(a, b))
    if (order === 'series') return l.sort((a, b) => (seriesOf(a) ?? a.title).localeCompare(seriesOf(b) ?? b.title, undefined, { sensitivity: 'base' }) || inSeries(a, b))
    return l // the engine's order: in progress, then last played, then newest
  }

  // Reloading the whole shelf on every scan event fights the scan for the database; once every 3 s is plenty.
  let reloadTimer: ReturnType<typeof setTimeout> | null = null
  function reloadSoon() { if (!reloadTimer) reloadTimer = setTimeout(() => { reloadTimer = null; void load() }, 3000) }

  // The open book.
  let openId: string | null = $state(null)
  let chapters: Chapter[] = $state([])
  let marks: Bookmark[] = $state([])
  let segments: Segment[] = $state([])
  let tab: 'chapters' | 'notes' | 'text' | 'summary' = $state('chapters')
  let summary: { summary: string, points: string[] } | null = $state(null)
  let summaryNote = $state('')
  let live: Record<string, number> = $state({})
  const book = $derived(books.find(b => b.id === openId) ?? null)
  const at = (b: Book) => live[b.id] ?? b.position
  const chapterAt = (t: number): Chapter | null => [...chapters].reverse().find(c => c.start <= t + 0.5) ?? null

  interface Cleanup {
    id: string, job: string, state: 'checking' | 'ready' | 'removing' | 'removed' | 'failed',
    checked: number, size: number
  }
  const android = isAndroidApp()
  let cleanup = $state<Cleanup | null>(null)
  let checking = $state(false)
  let cleanupError = $state('')
  let stopped = false
  const megabytes = (bytes: number) => (bytes / 1048576).toLocaleString(undefined, { maximumFractionDigits: 1 }) + ' MiB'
  async function checkCopy(id: string, confirmed?: Cleanup) {
    if (checking || playingThis || book?.id !== id || (confirmed && (confirmed.id !== id || confirmed.state !== 'ready'))) return
    checking = true
    cleanupError = ''
    cleanup = null
    try {
      let result = confirmed
        ? await call<Cleanup>('bookshelf', 'cleanup_remove', { id, job: confirmed.job, confirm: true })
        : await call<Cleanup>('bookshelf', 'cleanup_preview', { id })
      while (!stopped && (result.state === 'checking' || result.state === 'removing')) {
        cleanup = result
        await new Promise(resolve => setTimeout(resolve, 750))
        if (stopped) return
        result = await call<Cleanup>('bookshelf', 'cleanup_status', { job: result.job })
      }
      cleanup = result
      if (result.state === 'failed') {
        cleanupError = 'The server copy could not be verified. Reconnect to your server and check again.'
      } else if (result.state === 'removed') {
        if (openId === id) openId = null
        note = 'Offline copy removed. Your server book and listening history are kept.'
        await Promise.all([load(), loadServer()])
      }
    } catch (e) {
      cleanupError = notYet(e) ? 'Update Bookshelf and check your server connection.' : (e as Error).message
      cleanup = null
      await load()
    } finally {
      checking = false
    }
  }

  const notYet = (e: unknown) => e instanceof EngineError && (e.code === 'not_implemented' || e.code === 'bad_params' || e.code === 'not_found')
  const soon = (what: string) => `${what} comes with the next Bookshelf update.`

  let loading = false
  let queuedRefresh = false
  async function load() {
    if (loading) { queuedRefresh = true; return }
    loading = true
    try { books = await call<Book[]>('bookshelf', 'list', {}); status = 'ready' }
    catch (e) { if (e instanceof EngineError && e.missing) status = 'missing'; else { status = 'error'; problem = (e as Error).message } }
    finally {
      loading = false
      if (queuedRefresh && !stopped) { queuedRefresh = false; reloadSoon() }
    }
  }
  async function openBook(id: string, jump?: number) {
    if (id !== openId) cleanupError = ''
    openId = id; tab = 'chapters'; summary = null; summaryNote = ''; segments = []
    try {
      const r = await call<{ book: Book, chapters: Chapter[], bookmarks: Bookmark[] }>('bookshelf', 'get', { id })
      chapters = r.chapters; marks = r.bookmarks
      books = books.map(b => (b.id === id ? r.book : b))
    } catch (e) { note = (e as Error).message }
    if (jump !== undefined) void play(jump)
  }
  onMount(() => {
    void load(); void loadJobs(); void loadServer()
    const stop = listen(['bookshelf.progress', 'bookshelf.changed', 'bookshelf.scan', 'bookshelf.job', 'bookshelf.download'], ev => {
      if (ev.topic === 'bookshelf.changed' && (ev.data as { catalog?: boolean })?.catalog) {
        void loadServer()
        return
      }
      if (ev.topic === 'bookshelf.download') {
        const d = ev.data as { id: string, state: ServerBook['offline'], got?: number, size?: number }
        setOffline(d.id, { offline: d.state, got: d.got, size: d.size ?? server?.books.find(b => b.id === d.id)?.size })
        if (d.state === 'done') reloadSoon()
        if (d.state === 'none') { if (openId === d.id) openId = null; reloadSoon() }
        return
      }
      const d = ev.data as { id?: string, position?: number, state?: string, books_found?: number }
      if (ev.topic === 'bookshelf.progress' && d.id && typeof d.position === 'number') { live[d.id] = d.position; return }
      if (ev.topic === 'bookshelf.scan') {
        scan = { state: d.state ?? 'running', found: d.books_found ?? 0 }
        if (d.state === 'running') { reloadSoon(); return }
      }
      if (ev.topic === 'bookshelf.job') {
        const j = ev.data as Job
        jobs = jobs.some(x => x.job === j.job) ? jobs.map(x => (x.job === j.job ? j : x)) : [j, ...jobs]
        if (j.state === 'running') return
      }
      reloadSoon()
      if (openId && (!d.id || d.id === openId)) void openBook(openId)
    })
    return () => { stopped = true; clearTimeout(pollShelf); stop(); if (reloadTimer) clearTimeout(reloadTimer) }
  })

  // Search: titles here, and inside transcripts and notes once the engine can.
  const catalog = $derived([...books, ...serverNew])
  const remoteBooks = $derived(new Map(serverNew.map(b => [b.id, b])))
  const filtered = $derived(catalog.filter(b => {
    if (filter === 'finished' ? !b.finished : filter !== 'all' && b.kind !== filter) return false
    const q = query.trim().toLowerCase()
    return !q || [b.title, b.author, b.narrator, b.series].some(v => v?.toLowerCase().includes(q))
  }))
  // Both shelves group volumes before pagination.
  type Card<T extends Book = Book> = { kind: 'book', book: T } | { kind: 'series', name: string, books: T[] }
  const cards = $derived.by((): Card[] => {
    // A later volume may be the one in progress. Match before collapsing series.
    const list = ordered(filtered.filter(b => {
      switch (gridStatus()) {
        case 'done': return b.finished
        case 'going': return !b.finished && at(b) > 0
        case 'new': return !b.finished && !(at(b) > 0)
        default: return true
      }
    }))
    return groupBooks(list, grouped && !textOnly)
  })
  function groupBooks<T extends Book>(list: T[], enabled: boolean): Card<T>[] {
    if (!enabled) return list.map(b => ({ kind: 'book', book: b }))
    const groups = new Map<string, T[]>()
    for (const b of list) {
      const key = seriesOf(b)?.toLowerCase()
      if (!key) continue
      const volumes = groups.get(key)
      if (volumes) volumes.push(b)
      else groups.set(key, [b])
    }
    const out: Card<T>[] = []; const seen = new Set<string>()
    for (const b of list) {
      const k = seriesOf(b)?.toLowerCase()
      const g = k ? groups.get(k)! : null
      if (!g || g.length < 2) { out.push({ kind: 'book', book: b }); continue }
      if (seen.has(k!)) continue
      seen.add(k!); out.push({ kind: 'series', name: seriesOf(g[0])!, books: [...g].sort(inSeries) })
    }
    return out
  }
  const seriesBooks = $derived(openSeries ? ordered(catalog).filter(b => seriesOf(b)?.toLowerCase() === openSeries!.toLowerCase()).sort(inSeries) : [])
  // Filter, sort and group the complete catalog before mounting a window of cards.
  const PAGE = 80
  let visible = $state(PAGE)
  let serverVisible = $state(PAGE)
  let previousSearch = 'all:any:'
  $effect(() => {
    const search = filter + ':' + gridStatus() + ':' + (query.trim() || ((textOnly || showAll) ? bq.trim() : ''))
    if (previousSearch === search) return
    previousSearch = search
    ++serverRequest
    clearTimeout(pollShelf)
    const t = setTimeout(loadServer, 120)
    return () => clearTimeout(t)
  })
  $effect(() => {
    query; filter; openSeries; sort; grouped; bq; bstatus; bwhere
    visible = PAGE
  })
  $effect(() => {
    query; filter; sort; grouped
    serverSeries = ''
    serverVisible = PAGE
  })
  const isNewVolume = (b: Book) => !b.finished && !b.last_played && !b.position
  const seriesCards = $derived(new Map(cards.flatMap(c => c.kind === 'series' ? [[c.books[0].id, c] as const] : [])))
  const serverList = $derived(ordered(serverNew.filter(b => filter === 'all' || (filter === 'finished' ? b.finished : b.kind === filter))
    .filter(b => !query.trim() || [b.title, b.author, b.narrator, b.series].some(v => v?.toLowerCase().includes(query.trim().toLowerCase())))))
  const serverCards = $derived(groupBooks(serverList, grouped))
  let serverSeries = $state('')
  const selectedSeries = $derived(serverCards.find(c => c.kind === 'series' && c.name === serverSeries))
  const serverShown = $derived(selectedSeries?.kind === 'series'
    ? selectedSeries.books.map(book => ({ kind: 'book' as const, book }))
    : serverCards)
  function showVolumes(name: string) {
    serverOpen = true
    serverSeries = name
    serverVisible = PAGE
  }
  const reading = $derived(catalog.filter(b => !b.finished && at(b) > 0 && !b.locked).sort((a, b) => (b.last_played ?? 0) - (a.last_played ?? 0)).slice(0, 6))
  $effect(() => {
    const q = query.trim()
    if (q.length < 3) { hits = []; return }
    const t = setTimeout(async () => { try { hits = await call<Hit[]>('bookshelf', 'search', { query: q }) } catch { hits = [] } }, 250)
    return () => clearTimeout(t)
  })

  // Issue 360 shelf: the filtered books in order, series spines kept together; the grid opens below it.
  const shelfBooks = $derived(cards.map(c => c.kind === 'book' ? c.book : {
    ...c.books[0], title: c.name, series: c.name, locked: false, finished: c.books.every(b => b.finished),
    volumes: c.books.length, hasNew: c.books.some(isNewVolume)
  }))
  const ago = (t: number) => { const s = t > 1e12 ? t / 1000 : t; const m = Math.max(0, Math.round((Date.now() / 1000 - s) / 60)); return m < 60 ? `${m} min ago` : m < 1440 ? `${Math.round(m / 60)} h ago` : m < 2880 ? 'yesterday' : `${Math.round(m / 1440)} days ago` }
  let showAll = $state(false)
  // All-books grid filters (issue 360 Bookshelf mockup).
  let bq = $state('')
  let bstatus: 'any' | 'new' | 'going' | 'done' = $state('any')
  let bwhere: 'any' | 'here' | 'server' = $state('any')
  const shelfCount = $derived(shelfBooks.length + Math.max(0, (server?.total ?? 0) - (server?.books.length ?? 0)))
  let gridSort: Sort = $state('title')
  const gridShown = $derived(ordered(shelfBooks.filter(b => {
    const q = bq.trim().toLowerCase()
    if (q && !`${b.title} ${b.author ?? ''} ${b.narrator ?? ''}`.toLowerCase().includes(q) && !seriesCards.get(b.id)?.books.some(v => v.title.toLowerCase().includes(q))) return false
    if (bwhere === 'here' && (remoteBooks.has(b.id) || !b.here) && b.offline !== 'done') return false
    if (bwhere === 'server' && !remoteBooks.has(b.id)) return false
    return true
  }), gridSort))
  const gridTotal = $derived.by(() => gridShown.length + (bwhere === 'here' ? 0 : Math.max(0, (server?.total ?? 0) - (server?.books.length ?? 0))))
  async function loadNextShelfPage() {
    if (server?.next != null && !loadingMore) await readServer(server.next)
  }
  async function moreGrid() {
    await loadNextShelfPage()
    visible += PAGE
  }
  function openFromShelf(b: Book) {
    const series = seriesOf(b)
    if (series && seriesCards.has(b.id)) {
      openSeries = series
      showAll = false
      requestAnimationFrame(() => document.getElementById('volume-shelf')?.scrollIntoView({block: 'nearest'}))
      return
    }
    void selectBook(b)
  }
  function selectBook(b: Book) {
    const remote = remoteBooks.get(b.id)
    return remote ? streamBook(remote) : openBook(b.id)
  }
  let serverOpen = $state(false)
  const resumeFromShelf = (b: Book) => remoteBooks.has(b.id) ? streamBook(remoteBooks.get(b.id)!) : call('bookshelf', 'play', { id: b.id }).catch(e => { note = (e as Error).message })
  // Playing.
  async function play(from?: number) {
    if (!book) return
    note = ''
    try { await call('bookshelf', 'play', { id: book.id, ...(from !== undefined ? { from } : {}) }) } catch (e) { note = (e as Error).message }
  }
  const playingThis = $derived(!!book && player.status === 'playing' && (player.now?.id ?? '').includes(book.id))
  async function jump(seconds: number) {
    try { await call('player', 'jump', { seconds }) } catch { await player.seek(Math.max(0, player.seconds + seconds)).catch(() => {}) }
  }
  const SPEEDS = [0.75, 1, 1.25, 1.5, 1.75, 2, 2.5, 3]
  async function setSpeed(rate: number) {
    if (!book) return
    try { await call('player', 'set_speed', { rate }); await call('bookshelf', 'set', { id: book.id, speed: rate }).catch(() => {}); books = books.map(b => (b.id === book.id ? { ...b, speed: rate } : b)) }
    catch (e) { note = notYet(e) ? soon('Listening faster or slower') : (e as Error).message }
  }
  async function sleep(v: string) {
    try {
      await call('player', 'sleep', v === 'off' ? { off: true } : v === 'chapter' ? { at: 'chapter_end' } : { minutes: +v })
      note = v === 'off' ? 'Sleep timer off.' : v === 'chapter' ? 'Stops at the end of this chapter.' : `Stops in ${v} minutes.`
    } catch (e) { note = notYet(e) ? soon('The sleep timer') : (e as Error).message }
  }

  // Bookmarks and notes.
  async function removeMark(m: Bookmark) {
    if (!book) return
    try { await call('bookshelf', 'remove_bookmark', { id: book.id, bookmark: m.id }); marks = marks.filter(x => x.id !== m.id) } catch (e) { note = (e as Error).message }
  }

  // Read along: the transcript, with the part that's playing lit.
  let textNote = $state('')
  async function loadText() {
    if (!book) return
    textNote = ''
    if (book.transcript !== 'done' && book.transcript !== 'aligned') { segments = []; return }
    try { segments = (await call<{ segments: Segment[] }>('bookshelf', 'transcript', { id: book.id })).segments }
    catch (e) { textNote = notYet(e) ? soon('Reading along') : (e as Error).message }
  }
  $effect(() => { if (tab === 'text') void loadText() })
  const nowAt = $derived(book ? at(book) : 0)
  async function loadSummary() {
    if (!book) return
    summaryNote = ''
    try { summary = await call<{ summary: string, points: string[] }>('bookshelf', 'summary', { id: book.id }) }
    catch (e) { summaryNote = e instanceof EngineError && e.code === 'not_implemented' && e.message ? e.message : notYet(e) ? soon('Summaries') : (e as Error).message }
  }
  $effect(() => { if (tab === 'summary' && !summary) void loadSummary() })

  // Analysis and export.
  async function transcribe() {
    if (!book) return
    try { await call('bookshelf', 'transcribe', { id: book.id }); note = 'Transcribing in the background. It can take a while for a long book.'; void load() }
    catch (e) { note = notYet(e) ? soon('Transcribing') : (e as Error).message }
  }
  async function findChapters() {
    if (!book) return
    try { await call('bookshelf', 'find_chapters', { id: book.id }); note = 'Looking for chapters in the background.' }
    catch (e) { note = notYet(e) ? soon('Finding chapters') : (e as Error).message }
  }
  let dialog: 'repair' | 'align' | 'export' | 'edit' | 'remove' | 'transcribe-all' | null = $state(null)
  let alignPath = $state('')
  async function align() {
    if (!book || !alignPath.trim()) return
    try { await call('bookshelf', 'align', { id: book.id, text_path: alignPath.trim() }); dialog = null; note = 'Matching the text to the audio in the background.' }
    catch (e) { note = notYet(e) ? soon('Matching a text file') : (e as Error).message; dialog = null }
  }
  type Format = 'md' | 'docx' | 'pdf' | 'txt' | 'srt'
  const FORMATS: { id: Format, name: string, hint: string }[] = [
    { id: 'docx', name: 'Word (.docx)', hint: 'Best for NotebookLM and Google Docs' },
    { id: 'md', name: 'Markdown (.md)', hint: 'Obsidian, Notion' },
    { id: 'pdf', name: 'PDF', hint: 'To print or share' },
    { id: 'txt', name: 'Plain text', hint: 'With time stamps' },
    { id: 'srt', name: 'Subtitles (.srt)', hint: 'Transcript only' },
  ]
  let format: Format = $state('docx')
  let include = $state({ transcript: true, notes: true, chapters: true, summary: false })
  let exportNote = $state('')
  async function doExport() {
    if (!book) return
    exportNote = ''
    try { const r = await call<{ path: string }>('bookshelf', 'export', { id: book.id, format, include }); exportNote = `Saved to ${r.path}` }
    catch (e) { exportNote = notYet(e) ? soon('Export') : (e as Error).message }
  }
  async function toDrive() {
    if (!book) return
    exportNote = ''
    try { await call('bookshelf', 'send_to_drive', { id: book.id, include }); exportNote = 'Saved as a Google Doc in "AMP Verse Bookshelf". In NotebookLM, add it as a source from Google Drive.' }
    catch (e) { exportNote = notYet(e) ? 'Sending straight to Google Drive comes later. For now save it as Word (.docx), then in NotebookLM choose Add source › Upload.' : (e as Error).message }
  }
  let edit = $state({ title: '', author: '', narrator: '', series: '', kind: 'audiobook' as Kind })
  function startEdit() { if (book) { edit = { title: book.title, author: book.author ?? '', narrator: book.narrator ?? '', series: book.series ?? '', kind: book.kind }; dialog = 'edit' } }
  async function saveEdit() {
    if (!book) return
    try { await call('bookshelf', 'set', { id: book.id, ...edit, author: edit.author || null, narrator: edit.narrator || null, series: edit.series || null }); dialog = null; void openBook(book.id) }
    catch (e) { note = (e as Error).message; dialog = null }
  }
  let marking = $state('')
  async function setFinished(finished: boolean, target = book) {
    if (!target || marking) return
    const id = target.id
    marking = id
    note = ''
    try {
      await call('bookshelf', 'set_finished', { id, finished })
      books = books.map(b => b.id === id ? {...b, finished} : b)
      setOffline(id, {finished})
    } catch (e) { note = (e as Error).message }
    finally { marking = '' }
  }
  async function remove() {
    if (!book) return
    try { await call('bookshelf', 'remove', { id: book.id }); dialog = null; openId = null; void load() } catch (e) { note = (e as Error).message }
  }
  type Repair = {purge: boolean, token: string, files: {from: string, to: string}[]}
  let repairPlan = $state<Repair | null>(null)
  let repairBusy = $state(false)
  let repairMessage = $state('')
  let repairBook = $state('')
  let reviewPurge = $state(false)
  async function repair(action: 'preview' | 'copy' | 'purge') {
    if (!book || repairBusy) return
    const id = book.id
    if (action !== 'preview' && (dialog !== 'repair' || repairBook !== id || !repairPlan?.token || repairPlan.purge !== (action === 'purge'))) return
    if (action === 'purge' && !reviewPurge) return
    repairBook = id
    reviewPurge = false
    const token = action === 'preview' ? undefined : repairPlan?.token
    dialog = 'repair'
    repairBusy = true
    repairPlan = null
    repairMessage = ''
    try {
      const result = await call<Repair | null>('bookshelf','repair_copy',{id, action, token, confirm: action === 'purge'})
      if (book?.id !== id) return
      if (action === 'preview') repairPlan = result
      else if (action === 'copy') {
        repairMessage = 'Sorted copy verified. Your originals are still in place.'
        const receipt = await call<Repair>('bookshelf','repair_copy',{id,action:'preview'})
        if (book?.id === id) repairPlan = receipt
      } else repairMessage = 'Original downloads removed. Bookshelf uses the sorted copy.'
    } catch (e) { repairMessage = (e as Error).message }
    finally { repairBusy = false }
  }
  const bookMenu = (): MenuItem[] => book ? [
    { label: 'Transcript and chapters', children: [
      { label: book.transcript === 'done' || book.transcript === 'aligned' ? 'Transcribe again' : 'Transcribe', hint: 'For read-along, search and export', onselect: transcribe },
      { label: 'Match with a text file…', hint: 'EPUB, TXT, PDF or Word. Exact and faster', onselect: () => { alignPath = ''; dialog = 'align' } },
      { label: 'Find chapters', onselect: findChapters },
    ] },
    { label: 'Export…', hint: 'Transcript and notes, for NotebookLM and more', divider: true, onselect: () => { exportNote = ''; dialog = 'export' } },
    ...(!android ? [{ label: 'Repair MP3 downloads…', hint: 'Copy and sort, or review originals', onselect: () => void repair('preview') }] : []),
    { label: 'Edit details…', divider: true, onselect: startEdit },
    { label: book.finished ? 'Mark not finished' : 'Mark finished', onselect: () => setFinished(!book.finished) },
    { label: 'Remove from Bookshelf…', danger: true, divider: true, onselect: () => (dialog = 'remove') },
  ] : []

  const left = (b: Book) => Math.max(0, b.duration - at(b))
  const pct = (b: Book) => b.duration ? Math.min(100, (at(b) / b.duration) * 100) : 0
  const hours = (s: number) => s >= 3600 ? `${Math.floor(s / 3600)} h ${Math.round((s % 3600) / 60)} min` : `${Math.max(1, Math.round(s / 60))} min`
  const scriptLabel: Record<Script, string> = { none: 'Not transcribed', queued: 'Waiting to transcribe', running: 'Transcribing…', done: 'Transcribed', aligned: 'Matched to its text', failed: 'Transcribing failed' }
  const titleOf = (id: string) => catalog.find(b => b.id === id)?.title ?? 'A book'
</script>

{#snippet bookFilters()}
      <div class="gfilters">
        <label class="gsearch"><span aria-hidden="true">⌕</span><input bind:value={bq} aria-label="Filter books" placeholder="Filter by title, author or narrator" /></label>
        <div class="gkinds">{#each KINDS as k (k.id)}<button class="gchip" aria-pressed={filter === k.id} class:on={filter === k.id} onclick={() => (filter = k.id)}>{k.name}</button>{/each}</div>
        <select aria-label="Status" bind:value={bstatus}><option value="any">Any status</option><option value="new">Not started</option><option value="going">In progress</option><option value="done">Finished</option></select>
        <select aria-label="Where" bind:value={bwhere}><option value="any">On any device</option><option value="here">On this device</option>{#if server}<option value="server">On {server.name}</option>{/if}</select>
        <select aria-label="Sort books in the grid" bind:value={gridSort}>{#each SORTS as o (o.id)}<option value={o.id}>{o.id === 'title' ? 'Title A–Z' : o.name}</option>{/each}</select>
      </div>
{/snippet}
{#snippet bookPager()}
      <span class="showing">Showing {Math.min(visible, gridShown.length).toLocaleString()} of {gridTotal.toLocaleString()}{#if gridShown.length > visible || (bwhere !== 'here' && server?.next != null)} · <button class="link" disabled={loadingMore} onclick={moreGrid}>show more</button>{/if}</span>
{/snippet}
{#if textOnly}
  <section class="text-books" aria-label="Books">
    {@render bookFilters()}
    {#if note}<p role="status">{note}</p>{/if}
    {#if status === 'error'}<p role="alert">{problem} <button class="link" onclick={load}>Try again</button></p>{/if}
    {#if serverState === 'lost'}<p role="alert">{serverWhy || "Couldn't load server books."} <button class="link" onclick={loadServer}>Try again</button></p>{/if}
    <ul>
      {#each gridShown.slice(0, visible) as b (b.id)}
        <li>
          <span><strong>{b.title}</strong><br />{[b.author, b.narrator, KIND_NAME[b.kind], b.finished ? 'Finished' : ''].filter(Boolean).join(' · ')}</span>
          <button class="amp-btn small" disabled={b.locked} onclick={() => resumeFromShelf(b)}>{b.locked ? 'Locked' : at(b) > 0 && !b.finished ? 'Resume' : 'Play'}</button>
        </li>
      {/each}
    </ul>
    {#if !gridShown.length && (status === 'loading' || serverState === 'loading')}<p>Loading books…</p>
    {:else if !gridShown.length && status === 'ready' && serverState !== 'lost'}<p>No matching books.</p>{/if}
    {@render bookPager()}
  </section>
{:else}
<main class="shelf">
  {#if !book}
    <header class="top">
      <h1 class="lib">Bookshelf</h1>
      <SearchField bind:value={query} placeholder="Search books and spoken word" label="Search Bookshelf" />
      <button class="amp-btn primary" onclick={() => (adding = true)}>+ Add books</button>
      <MeBadge size={30} withName />
    </header>
    {#if status === 'ready'}<ResumePlayback owner="bookshelf" title={id => catalog.find(b => b.id === id)?.title} />{/if}
    {#if note}<p class="amp-help" role="status">{note}</p>{/if}

    {#if (scan && scan.state === 'running') || running || waiting || failedJobs || (scan && scan.state === 'failed')}
      <section class="activity" aria-label="What Bookshelf is doing">
        {#if scan?.state === 'running'}
          <div class="act"><span class="dot"></span><span class="what"><b>Finding books</b><small>{scan.found.toLocaleString()} found so far</small></span></div>
        {:else if scan?.state === 'failed'}
          <div class="act"><span class="what"><b>Some folders couldn't be read</b><small>{scan.found.toLocaleString()} books were added. Add the folder again to retry the rest.</small></span></div>
        {/if}
        {#if running}
          <div class="act"><span class="dot"></span><span class="what"><b>Transcribing {titleOf(running.id)}</b>
            <small>{running.total ? `${Math.floor((running.done / running.total) * 100)}%` : 'Starting…'}{waiting ? ` · ${waiting.toLocaleString()} more waiting` : ''}</small></span>
            <span class="bar wide"><span style:width="{running.total ? (running.done / running.total) * 100 : 0}%"></span></span>
            <button class="amp-btn small" onclick={() => cancelJob(running!)}>Stop</button></div>
        {:else if waiting}
          <div class="act"><span class="what"><b>{waiting.toLocaleString()} {waiting === 1 ? 'book' : 'books'} waiting to be transcribed</b><small>Starts when the computer has a moment.</small></span></div>
        {/if}
        {#if failedJobs}<div class="act"><span class="what"><b>{failedJobs.toLocaleString()} {failedJobs === 1 ? 'book' : 'books'} couldn't be transcribed</b><small>Open one and choose Transcribe to try again.</small></span></div>{/if}
      </section>
    {/if}

    {#if openSeries}
      <div class="series-head"><button class="amp-btn small" onclick={() => (openSeries = null)}>‹ All books</button><b>{openSeries}</b><span class="dim">{seriesBooks.length} volumes</span></div>
    {/if}

    {#if status === 'loading'}
      <p class="dim" role="status">Loading books…</p>
    {:else if status === 'missing'}
      <div class="calm"><b>Bookshelf isn't installed yet.</b><p>It arrives as an add-on. Manage add-ons › Browse.</p></div>
    {:else if status === 'error'}
      <p class="amp-error">{problem} <button class="link" onclick={load}>Try again</button></p>
    {:else if status === 'ready' && !catalog.length && !query && filter === 'all' && (serverState === 'none' || serverState === 'unpaired')}
      <div class="calm"><b>Your shelf is empty.</b>
        <p>Add a folder of audiobooks, trainings or talks: M4B files, or a folder of MP3s per book. Files stay where they are.</p>
        <p class="dim">Books bought on Audible are locked to Audible's apps and can't be added. DRM-free books, like those from Libro.fm, work.</p>
        <button class="amp-btn primary" onclick={() => (adding = true)}>+ Add books</button></div>
    {/if}

    {#if hits.length}
      <section aria-label="Found inside books">
        <div class="amp-label">Said in your books</div>
        <ul class="hits">
          {#each hits as h, i (i)}
            <li><button onclick={() => openBook(h.book, h.at)}>
              <span class="when">{titleOf(h.book)} · {clock(h.at)}{h.kind === 'note' ? ' · your note' : h.kind === 'chapter' ? ' · chapter' : ''}</span>
              <span class="said">{h.text}</span></button></li>
          {/each}
        </ul>
      </section>
    {/if}


    {#if catalog.length || query || filter !== 'all' || showAll || openSeries}
      <section class="wood" class:allopen={showAll || !!openSeries} aria-label="My shelf">
        <div class="shelfhead"><h2 class="lib">My shelf</h2>
      <div class="tools in">
        <label class="sort"><span class="amp-label">Sort</span>
          <select class="amp-field" bind:value={sort} aria-label="Sort books">{#each SORTS as o (o.id)}<option value={o.id}>{o.name}</option>{/each}</select></label>
        <Chip selected={grouped} onclick={() => { grouped = !grouped; openSeries = null }}>Group series</Chip>
        <span class="grow"></span>
        <span class="dim count">{books.length.toLocaleString()} {books.length === 1 ? 'book' : 'books'}{searchable ? ` · ${searchable.toLocaleString()} searchable` : ''}</span>
        {#if untranscribed.length}<button class="amp-btn small" onclick={() => (dialog = 'transcribe-all')}>Transcribe all…</button>{/if}
      </div>
        </div>
    <div class="chips kinds" role="tablist" aria-label="Show">
      {#each KINDS as k (k.id)}<Chip selected={filter === k.id} onclick={() => (filter = k.id)}>{k.name}</Chip>{/each}
    </div>

        {#if shelfBooks.length}
        <Shelf books={shelfBooks} onmore={loadNextShelfPage} onopen={openFromShelf} onresume={resumeFromShelf} left={b => b.duration ? `${hours(left(b))} left` : 'Duration unavailable'} />
        {:else}<p class="dim">No books match these filters.</p>{/if}
        <div class="lip" aria-hidden="true"></div>
        <button class="allbtn" aria-expanded={showAll} onclick={() => (showAll = !showAll)}>{showAll ? '▴' : '▾'} {showAll ? 'Hide' : 'Show'} all books · {shelfCount.toLocaleString()}</button>
    {#if showAll}
      <div class="allhead"><button aria-label="Back to my shelf" onclick={() => { openSeries = null; showAll = false }}>‹</button><h2 class="lib">All books</h2><span>{shelfCount.toLocaleString()}</span><button class="amp-btn primary" onclick={() => (adding = true)}>+ Add</button></div>
      {@render bookFilters()}
      <ul class="grid all" aria-label="Books">
        {#each gridShown.slice(0, visible) as b (b.id)}
          <li><button class="book" onclick={() => openFromShelf(b)} disabled={b.locked} title={b.locked ? 'Locked by Audible. Only Audible\'s apps can play it.' : b.title}>
            <span class="cover" style:background={coverBackground(b)}>{b.cover ? '' : b.title}
              {#if b.finished}<span class="done" aria-label="Finished">DONE</span>{/if}</span>
            <b class="name">{b.title}</b>
            <span class="by">{b.locked ? 'Locked by Audible' : b.author ?? KIND_NAME[b.kind]}</span>
            {#if android && b.offline === 'done'}<span class="by">Saved offline</span>{/if}
            {#if b.transcript === 'queued' || b.transcript === 'running' || b.transcript === 'failed'}<span class="tx {b.transcript}">{b.transcript === 'running' ? 'Transcribing…' : b.transcript === 'queued' ? 'Waiting to transcribe' : 'Transcribing failed'}</span>{/if}
            <span class="bar"><span style:width="{b.finished ? 100 : pct(b)}%"></span></span>
          </button></li>
        {/each}
      </ul>
      {@render bookPager()}
      {/if}

      </section>
    {/if}
    {#if openSeries || (reading.length && !query && filter === 'all')}
      <section class="wood" id="volume-shelf" aria-label={openSeries ? 'Volumes' : 'Continue listening'}>
        <h2 class="lib">{openSeries ? openSeries + ' · Volumes' : 'Continue listening'}</h2>
        {#if openSeries}<button class="amp-btn small" onclick={() => openSeries = null}>Back to Continue listening</button>{/if}
        <div class="row">
          {#each (openSeries ? seriesBooks : reading) as b (b.id)}
            <div class:volume={openSeries != null} class="entry">
            <button class="cont" disabled={b.locked} onclick={() => openSeries ? selectBook(b) : resumeFromShelf(b)}>
              <span class="cover sm" style:background={coverBackground(b)}>{b.cover ? '' : b.title}</span>
              <span class="t"><b>{b.title}</b>{#if openSeries && isNewVolume(b)}<strong class="amp-label">NEW</strong>{/if}<span>{b.author ?? ''}</span><span class="bar"><span style:width="{pct(b)}%"></span></span>{#if b.duration}<span>{hours(left(b))} left</span>{/if}{#if b.last_device}<span class="where">Last played on {b.last_device}{b.last_played ? ` · ${ago(b.last_played)}` : ''}</span>{/if}</span>
              <span class="cplay" aria-hidden="true">▶</span>
            </button>
            {#if openSeries && !b.locked}
              <button class="amp-btn small" disabled={!!marking} aria-pressed={b.finished} onclick={() => setFinished(!b.finished, b)}>{marking === b.id ? 'Saving…' : b.finished ? '✓ Finished · Undo' : 'Mark finished'}</button>
            {/if}
            </div>
          {/each}
        </div>
      </section>
    {/if}
    {#if serverState === 'ready' && server && serverNew.length && !openSeries}
      <section class="srv" aria-labelledby="srv-h">
        <div class="strip">
          <span class="sname"><b id="srv-h">On {server.name}</b><span>Not on this device yet · stream or download</span></span>
          <span class="ssep" aria-hidden="true"></span>
          {#each (serverOpen ? [] : serverCards.slice(0, 2)) as card}
            {#if card.kind === 'series'}
              <button class="amp-btn small series-preview" onclick={() => showVolumes(card.name)}>{card.name} · {card.books.length} volumes</button>
            {:else}
              {@const b = card.book}
              <div class="sitem">
                <span class="scov" style:background={coverBackground(b)}></span>
                <span class="st"><b>{b.title}</b><span>{b.author ?? KIND_NAME[b.kind]}{b.size ? ` · ${mb(b.size)}` : ''}</span></span>
                <Share kind="book" id={b.id} title={b.title} />
                <button class="sbtn" aria-label="Stream {b.title}" onclick={() => streamBook(b)}>▶</button>
                <button class="sbtn" aria-label="Download {b.title}" disabled={b.offline === 'downloading' || b.offline === 'done'} onclick={() => download(b)}>{b.offline === 'done' ? '✓' : '↓'}</button>
              </div>
            {/if}
          {/each}
          <button class="link sall" aria-expanded={serverOpen} onclick={() => { serverOpen = !serverOpen; serverSeries = '' }}>{serverOpen ? 'Hide' : `See all ${(server.total ?? serverNew.length).toLocaleString()} ›`}</button>
          {#if serverNew.some(b => b.offline === 'none' || b.offline === 'failed') && serverOpen && !selectedSeries}<button class="amp-btn small" onclick={downloadAll}>Download all</button>{/if}
        </div>
        {#if serverOpen}
        {#if selectedSeries}<button class="amp-btn small" onclick={() => showVolumes('')}>‹ All server books</button> <b>{serverSeries}</b>{/if}
        <ul class="grid" aria-label="Books on {server.name}">
          {#each serverShown.slice(0, serverVisible) as card (card.kind === 'series' ? 'series:' + card.name : card.book.id)}
            {#if card.kind === 'series'}
              <li class="sb">
                <button class="book" onclick={() => showVolumes(card.name)} title={card.name}>
                  <span class="cover" style:background={coverBackground(card.books[0])}>{card.books[0].cover ? '' : card.name}</span>
                  <b class="name">{card.name}</b>
                  <span class="by">{card.books.length} volumes ›</span>
                </button>
              </li>
            {:else}
              {@const b = card.book}
              <li class="sb">
                <button class="book" onclick={() => streamBook(b)} title="Stream {b.title}">
                  <span class="cover" style:background={coverBackground(b)}>{b.cover ? '' : b.title}</span>
                  <b class="name">{b.title}</b>
                  <span class="by">{b.author ?? KIND_NAME[b.kind]}{b.size ? ` · ${mb(b.size)}` : ''}</span>
                </button>
                <Share kind="book" id={b.id} title={b.title} />
                {#if b.offline === 'downloading'}
                  <span class="bar"><span style:width="{b.size && b.got ? (b.got / b.size) * 100 : 2}%"></span></span>
                  <span class="tx running">Downloading{b.size && b.got ? ` ${Math.floor((b.got / b.size) * 100)}%` : '…'}</span>
                {:else if b.offline === 'done'}
                  <span class="tx">On this device</span>
                {:else}
                  <button class="amp-btn small" onclick={() => download(b)}>{b.offline === 'failed' ? 'Try download again' : 'Download'}</button>
                {/if}
              </li>
            {/if}
          {/each}
        </ul>
        {/if}
        {#if serverShown.length > serverVisible || server.next != null}
          <button class="amp-btn small" disabled={loadingMore} onclick={moreServerBooks}>Show more server books</button>
        {/if}
      </section>
    {:else if serverState === 'loading'}
      <p class="dim" role="status">Loading books from your server&hellip;</p>
    {:else if serverState === 'unpaired'}
      <p class="dim">Pair in Remote to see books from your server. <button class="link" onclick={loadServer}>Try again</button></p>
    {:else if serverState === 'ready' && server && !openSeries}
      <p class="dim">{server.books.some(b => !b.locked) ? 'All available books from ' + server.name + ' are on this device.' : 'No books are available to this profile on ' + server.name + '.'} <button class="link" onclick={loadServer}>Refresh server books</button></p>
    {:else if serverState === 'soon'}
      <p class="dim">Books on your server show up here with the next Bookshelf update.</p>
    {:else if serverState === 'lost'}
      <p class="dim">Couldn't load books from the server.{serverWhy ? ` (${serverWhy})` : ''} <button class="link" onclick={loadServer}>Try again</button></p>
    {/if}
  {:else}
    <!-- One book -->
    <button class="amp-btn small back" onclick={() => (openId = null)}>‹ Bookshelf</button>
    <header class="head">
      <span class="cover lg" style:background={book.cover ? `center/cover url("${book.cover}")` : undefined}>{book.cover ? '' : book.title.slice(0, 1)}</span>
      <div class="meta">
        <div class="amp-label">{KIND_NAME[book.kind]}{book.series ? ` · ${book.series}${book.series_index ? ` #${book.series_index}` : ''}` : ''}</div>
        <h1 class="amp-display">{book.title}</h1>
        <div class="by">{[book.author, book.narrator && `read by ${book.narrator}`].filter(Boolean).join(' · ')}</div>
        <div class="dim">{hours(book.duration)} · {book.finished ? 'Finished' : `${hours(left(book))} left`} · {scriptLabel[book.transcript]}</div>
      </div>
      <MenuButton label="Options for {book.title}" title={book.title} items={bookMenu} />
    </header>

    {#if android && book.offline === 'done'}
      <section class="offline-copy" aria-label="Offline copy">
        <strong>Saved offline {book.size ? '· ' + megabytes(book.size) : ''}</strong>
        {#if checking}
          <p role="status">{cleanup?.state === 'removing' ? 'Checking again before removal' : 'Checking the server copy'}{cleanup?.size ? ' · ' + Math.floor(100 * cleanup.checked / cleanup.size) + '%' : '…'}</p>
        {:else if playingThis}
          <p class="dim">Pause this book before checking its offline copy.</p>
        {:else if cleanup?.id === book.id && cleanup.state === 'ready'}
          <p role="status">Server copy verified. Free {megabytes(cleanup.size)} on this device? Your server copy, bookmarks, notes and listening position stay saved. We’ll check the full book again before removal.</p>
          <div class="controls">
            <button class="amp-btn" onclick={() => (cleanup = null)}>Keep offline</button>
            <HoldButton label="Hold to remove offline copy" done="Checking again…" onconfirm={() => { if (book && cleanup) void checkCopy(book.id, cleanup) }} />
          </div>
        {:else}
          <p class="dim">Check the full book against your server before freeing space. Each check transfers the book once. Use Wi-Fi to save mobile data.</p>
          {#if cleanupError}<p role="alert">{cleanupError}</p>{/if}
          <button class="amp-btn" onclick={() => { if (book) void checkCopy(book.id) }}>Check server copy</button>
        {/if}
      </section>
    {/if}
    <div class="controls">
      <button class="amp-btn small" onclick={() => jump(-15)} aria-label="Back 15 seconds">−15</button>
      <button class="amp-btn primary big" onclick={() => (playingThis ? player.toggle() : play())}>
        <Icon name={playingThis ? 'pause' : 'play'} size={18} />
        {playingThis ? 'Pause' : at(book) > 0 && !book.finished ? `Resume${chapterAt(at(book)) ? ` · ${chapterAt(at(book))!.title}` : ''}` : 'Play'}
      </button>
      <button class="amp-btn small" onclick={() => jump(30)} aria-label="Forward 30 seconds">+30</button>
      <Share kind="book" id={book.id} title={book.title} />
      <BookNotes bookId={book.id} seconds={live[book.id] ?? book.position} onsave={m => { marks = [...marks, m].sort((a,b) => a.at - b.at); tab = 'notes' }} />
    </div>
    <div class="controls">
      <label class="sel">Speed
        <select class="amp-field" value={book.speed ?? 1} onchange={e => setSpeed(+e.currentTarget.value)}>
          {#each SPEEDS as s}<option value={s}>{s}×</option>{/each}
        </select></label>
      <label class="sel">Sleep
        <select class="amp-field" value="" onchange={e => { sleep(e.currentTarget.value); e.currentTarget.value = '' }}>
          <option value="" disabled>Timer…</option><option value="15">15 min</option><option value="30">30 min</option><option value="60">1 hour</option>
          <option value="chapter">End of chapter</option><option value="off">Off</option>
        </select></label>
      <span class="bar wide"><span style:width="{pct(book)}%"></span></span>
    </div>
    {#if note}<p class="amp-help" role="status">{note}</p>{/if}

    <div class="tabs" role="tablist" aria-label="Book">
      {#each [['chapters', 'Chapters'], ['notes', `Notes${marks.length ? ` (${marks.length})` : ''}`], ['text', 'Read along'], ['summary', 'Summary']] as [id, name] (id)}
        <button role="tab" aria-selected={tab === id} class:on={tab === id} onclick={() => (tab = id as typeof tab)}>{name}</button>
      {/each}
    </div>

    {#if tab === 'chapters'}
      <ol class="list">
        {#each chapters as c (c.index)}
          {@const now = nowAt >= c.start && nowAt < c.end}
          <li class:now><button onclick={() => play(c.start)}><span class="n">{c.index + 1}</span><span class="t">{c.title}</span><span class="dim">{clock(c.end - c.start)}</span></button></li>
        {:else}<li class="calm">No chapters yet. ☰ › Find chapters.</li>{/each}
      </ol>
    {:else if tab === 'notes'}
      <ul class="list">
        {#each marks as m (m.id)}
          <li class="mark">
            <button onclick={() => play(m.at)}><span class="n">{clock(m.at)}</span>
              <span class="t">{#if m.quote}<q>{m.quote}</q>{/if}{#if m.note}<span class="mine">{m.note}</span>{/if}{#if !m.quote && !m.note}<span class="dim">Bookmark</span>{/if}</span></button>
            <button class="x" aria-label="Remove bookmark at {clock(m.at)}" onclick={() => removeMark(m)}>✕</button>
          </li>
        {:else}<li class="calm">Press Bookmark while listening to save a moment and a note. Once the book is transcribed, the words just before it are saved with it.</li>{/each}
      </ul>
    {:else if tab === 'text'}
      {#if textNote}<p class="amp-help">{textNote}</p>{/if}
      {#if segments.length}
        <div class="read">
          {#each segments as s, i (i)}
            <button class="seg" class:now={nowAt >= s.start && nowAt < s.end} onclick={() => play(s.start)}><span class="ts">{clock(s.start)}</span> {s.text}</button>
          {/each}
        </div>
      {:else if !textNote}
        <div class="calm"><b>{scriptLabel[book.transcript]}.</b>
          <p>Transcribe it to read along, search what's said and export the text. Have the book as text (EPUB, TXT, PDF)? Matching it is faster and exact.</p>
          <div class="acts"><button class="amp-btn primary" onclick={transcribe}>Transcribe</button><button class="amp-btn" onclick={() => { alignPath = ''; dialog = 'align' }}>Match with a text file…</button></div></div>
      {/if}
    {:else}
      {#if summary}
        <p>{summary.summary}</p>
        {#if summary.points.length}<ul class="points">{#each summary.points as p}<li>{p}</li>{/each}</ul>{/if}
      {:else}<p class="amp-help">{summaryNote || 'Making a summary…'}</p>{/if}
    {/if}
  {/if}
</main>
{/if}

<AddFolderDialog open={adding} title="Add books" label="Folder with audiobooks or trainings" confirm="Add to Bookshelf"
  note="Each M4B file, or each folder of MP3s, becomes one book. Nothing is copied or moved."
  onclose={() => (adding = false)}
  onpick={async p => { try { await call('bookshelf', 'add_folder', { path: p }); note = 'Looking for books in the background.' } catch (e) { note = notYet(e) ? soon('Adding books') : (e as Error).message } }} />

<Dialog open={dialog === 'align'} title="Match with a text file" onclose={() => (dialog = null)}>
  <p class="amp-help">For a book read by a computer voice, or one you have as an e-book: AMP Verse lines the text up with the audio instead of transcribing it. It's faster and exact.</p>
  <label class="amp-help" for="al-path">Text file on the computer or server (EPUB, TXT, PDF or Word)</label>
  <input id="al-path" class="amp-field" bind:value={alignPath} placeholder="D:\Books\My book.epub" />
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (dialog = null)}>Cancel</button>
    <button class="amp-btn primary" disabled={!alignPath.trim()} onclick={align}>Match</button>
  {/snippet}
</Dialog>

<Dialog open={dialog === 'export'} title="Export" onclose={() => (dialog = null)}>
  <span class="amp-label">Include</span>
  {#each [['transcript', 'Transcript'], ['notes', 'Bookmarks and notes'], ['chapters', 'Chapters'], ['summary', 'Summary']] as [k, name] (k)}
    <label class="check"><input type="checkbox" bind:checked={include[k as keyof typeof include]} /> {name}</label>
  {/each}
  <span class="amp-label">As</span>
  {#each FORMATS as f (f.id)}
    <label class="check"><input type="radio" name="fmt" value={f.id} bind:group={format} /> {f.name} <span class="dim">· {f.hint}</span></label>
  {/each}
  <p class="amp-help">For NotebookLM: save as Word, then in NotebookLM choose Add source › Upload. It can then make study guides, audio overviews and infographics from it.</p>
  {#if exportNote}<p class="amp-help" role="status">{exportNote}</p>{/if}
  {#snippet actions()}
    <button class="amp-btn" onclick={toDrive}>Save to Google Drive</button>
    <button class="amp-btn primary" onclick={doExport}>Save file</button>
  {/snippet}
</Dialog>

<Dialog open={dialog === 'repair'} title="Repair MP3 downloads" onclose={() => { if (!repairBusy) dialog = null }}>
  {#if repairBusy}<p role="status">Checking book files…</p>{/if}
  {#if repairMessage}<p role="status">{repairMessage}</p>{/if}
  {#if repairPlan}
    <p>{repairPlan.purge ? 'Optional cleanup. Purging permanently deletes only the original .mp3.download files below after verifying the copies again.' : 'Create sorted MP3 copies and use them in Bookshelf. The original files stay in place.'}</p>
    {#if reviewPurge}<p role="alert">Permanently remove {repairPlan.files.length} original download files? The sorted copies will remain.</p>{/if}
    {#each repairPlan.files as file}
      <p style="overflow-wrap:anywhere">{file.from}<br />→ {file.to}</p>
    {/each}
  {/if}
  {#snippet actions()}
    <button class="amp-btn" disabled={repairBusy} onclick={() => dialog = null}>{repairPlan?.purge ? 'Keep originals' : 'Close'}</button>
    {#if repairPlan?.purge && !reviewPurge}
      <button class="amp-btn" onclick={() => reviewPurge = true}>Review purge</button>
    {:else if repairPlan?.purge}
      <HoldButton label="Hold to purge originals" done="Checking again…" onconfirm={() => void repair('purge')} />
    {:else if repairPlan}
      <button class="amp-btn primary" onclick={() => void repair('copy')}>Copy and sort</button>
    {/if}
  {/snippet}
</Dialog>

<Dialog open={dialog === 'edit'} title="Edit details" onclose={() => (dialog = null)}>
  {#each [['title', 'Title'], ['author', 'Author or speaker'], ['narrator', 'Read by'], ['series', 'Series']] as [k, name] (k)}
    <label class="amp-help" for="ed-{k}">{name}</label>
    <input id="ed-{k}" class="amp-field" bind:value={edit[k as 'title']} />
  {/each}
  <label class="amp-help" for="ed-kind">Kind</label>
  <select id="ed-kind" class="amp-field" bind:value={edit.kind}>{#each Object.entries(KIND_NAME) as [id, name]}<option value={id}>{name}</option>{/each}</select>
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (dialog = null)}>Cancel</button>
    <button class="amp-btn primary" disabled={!edit.title.trim()} onclick={saveEdit}>Save</button>
  {/snippet}
</Dialog>

<Dialog open={dialog === 'transcribe-all'} title="Transcribe all books" onclose={() => (dialog = null)}>
  <p>Transcribe {untranscribed.length.toLocaleString()} {untranscribed.length === 1 ? 'book' : 'books'} so you can search what's said in them and export the text?</p>
  <p class="dim">It runs on this computer, one book at a time, and a long book can take a while. You can stop it any time.</p>
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (dialog = null)}>Cancel</button>
    <button class="amp-btn primary" disabled={queueing} onclick={transcribeAll}>{queueing ? 'Adding…' : 'Transcribe all'}</button>
  {/snippet}
</Dialog>

<Dialog open={dialog === 'remove'} title="Remove from Bookshelf" onclose={() => (dialog = null)}>
  <p>Remove <b>{book?.title}</b> from Bookshelf? Its files stay where they are. Your notes for it are removed.</p>
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (dialog = null)}>Cancel</button>
    <button class="amp-btn primary" onclick={remove}>Remove</button>
  {/snippet}
</Dialog>

<style>
  .entry { display: contents; }
  .entry.volume { display: flex; flex-direction: column; min-width: 0; }
  .text-books { min-width: 0; width: 100%; box-sizing: border-box; padding: 12px; }
  .text-books ul { list-style: none; padding: 0; margin: 0; }
  .text-books li { display: flex; align-items: center; justify-content: space-between; gap: 12px; padding: 12px 0; border-bottom: 1px solid var(--amp-line); }
  .text-books li span { overflow-wrap: anywhere; color: var(--amp-text-soft); }
  .text-books strong { color: var(--amp-text); }

  /* Issue 360 Bookshelf mockup: all-books grid inside the shelf panel, server strip. */
  .gfilters { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; margin: 4px 0 10px; }
  .gsearch { flex: 1 1 240px; display: flex; align-items: center; gap: 8px; height: 34px; padding: 0 12px; border-radius: 8px; border: 1px solid var(--amp-border); background: color-mix(in srgb, var(--amp-bg) 50%, transparent); color: var(--amp-text-dim); }
  .gsearch input { flex: 1; min-width: 0; border: 0; background: none; color: var(--amp-text); font: inherit; font-size: 13px; outline: none; }
  .gchip { height: 30px; padding: 0 12px; border-radius: 999px; border: 1px solid var(--amp-border); background: transparent; color: var(--amp-text-soft); font: 700 12px var(--amp-font); cursor: pointer; }
  .gchip.on { background: var(--amp-accent); border-color: var(--amp-accent); color: var(--amp-on-accent); }
  .gfilters select { height: 32px; border-radius: 8px; border: 1px solid var(--amp-border); background: var(--amp-panel); color: var(--amp-text); font: 600 12px var(--amp-font); padding: 0 8px; }
  .allhead { display: none; }
  .gkinds { display: flex; gap: 6px; overflow-x: auto; max-width: 100%; }
  .gchip { flex: none; font-family: 'Libre Baskerville', Georgia, serif; }
  .gsearch { min-width: 0; }
  .gsearch:focus-within { outline: 2px solid var(--amp-accent); }
  .grid.all { grid-template-columns: repeat(8, minmax(0, 1fr)); gap: 14px; }
  @media (max-width: 1100px) { .grid.all { grid-template-columns: repeat(5, minmax(0, 1fr)); } }
  .grid .cover, .cont .cover.sm {
    aspect-ratio: 2 / 3; border-radius: 4px; box-sizing: border-box; padding: 7px 6px;
    display: block; min-width: 0; min-height: 0; overflow: hidden; overflow-wrap: anywhere;
    color: var(--shelf-ink); font: 700 13px/1.25 'Libre Baskerville', Georgia, serif;
    box-shadow: inset 4px 0 rgb(0 0 0 / .18);
  }
  .grid.all .done { top: 4px; bottom: auto; right: 4px; width: auto; height: auto; border-radius: 3px; font: 800 9px var(--amp-font); padding: 1px 4px; }
  .grid .name, .grid .by, .cont .t > span { display: block; width: 100%; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .grid.all .by { font-size: 12px; }
  .grid.all .book > .bar { width: 100%; height: 3px; }
  .grid.all .book:has(.done) .bar span { background: var(--amp-ok); }
  .showing { display: block; text-align: center; font-size: 12px; color: var(--amp-text-muted); margin: 8px 0; }
  .strip { display: flex; align-items: center; gap: 14px; padding: 10px 14px; border-radius: 12px; border: 1px solid var(--amp-line); background: var(--amp-panel); flex-wrap: wrap; }
  .sname { display: flex; flex-direction: column; }
  .sname span, .st span { font-size: 12px; color: var(--amp-text-muted); }
  .ssep { width: 1px; height: 36px; background: var(--amp-line); }
  .sitem { display: flex; align-items: center; gap: 10px; }
  .scov { width: 32px; height: 46px; border-radius: 3px; background: linear-gradient(135deg, var(--amp-accent), var(--amp-accent-violet)); flex: none; }
  .st { display: flex; flex-direction: column; min-width: 0; max-width: 180px; }
  .st b { font-size: 13px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .sbtn { width: 30px; height: 30px; border-radius: 50%; border: 1px solid var(--amp-border); background: transparent; color: var(--amp-text); cursor: pointer; }
  .cont .where { font-size: 11px; color: var(--amp-text-dim); }
  .series-preview { max-width: 100%; white-space: normal; overflow-wrap: anywhere; }
  .sall { margin-left: auto; color: var(--amp-accent); font-weight: 700; }
  .cont { flex: 1 0 calc((100% - 20px) / 3); min-width: min(290px, 100%); scroll-snap-align: start; display: flex; align-items: center; gap: 12px; padding: 0; border: 0; background: none; color: var(--amp-text); text-align: left; cursor: pointer; font: inherit; }
  .cont .cover.sm { flex: none; width: 30%; max-width: 112px; }
  .cont .t { flex: 1; text-align: left; gap: 7px; }
  .cont .t .bar { height: 4px; background: var(--amp-raised); }
  .cont .t .bar span { display: block; height: 100%; background: var(--amp-accent); }
  .cplay { width: 36px; height: 36px; border-radius: 50%; background: var(--amp-text); color: var(--amp-on-text); display: grid; place-items: center; font-size: 12px; flex: none; }
  .shelfhead { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; }
  .shelfhead .tools.in { flex: 1; margin: 0; justify-content: flex-end; }
  .tools.in .grow, .tools.in .count, .tools.in .sort > span { display: none; }
  .chips.kinds { flex-wrap: nowrap; gap: 5px; overflow-x: auto; }
  .chips.kinds :global(button) { flex: 1 0 auto; justify-content: center; padding: 0 10px; color: var(--amp-text); border-radius: 6px; border: 0; border-bottom: 2px solid transparent; font-family: 'Libre Baskerville', Georgia, serif; background: color-mix(in srgb, var(--amp-bg-deep) 44%, transparent); }
  .chips.kinds :global(button[aria-pressed="true"]) { color: var(--amp-accent); background: color-mix(in srgb, var(--amp-accent) 9%, transparent); border-bottom-color: var(--amp-accent); }
  .top h1.lib { font-size: 34px; }
  .top { align-items: center; }
  .shelf > * { min-width: 0; }
  .sitem { max-width: 100%; }
  .sbtn { flex: none; }
  .wood[aria-label="My shelf"] { border: 1px solid color-mix(in srgb, var(--amp-warn) 14%, transparent); }
  .wood .lip { margin: -10px 0 0; }
  .lib { font-family: 'Libre Baskerville', Georgia, serif; font-weight: 700; margin: 0; }
  h1.lib { font-size: 38px; margin-right: auto; }
  h2.lib { font-size: 25px; }
  .wood { position: relative; display: flex; flex-direction: column; gap: 10px; padding: 16px 16px 0; border-radius: 14px;
    --walnut: color-mix(in srgb, rgb(87 49 29) 80%, var(--amp-bg-deep));
    --grain: repeating-linear-gradient(179deg, transparent 0 3px, rgb(0 0 0 / .13) 4px, transparent 5px 8px, rgb(230 158 97 / .055) 9px, transparent 10px 14px);
    background: var(--grain), linear-gradient(180deg, color-mix(in srgb, var(--walnut) 35%, var(--amp-bg-deep)), var(--amp-bg-deep));
    border-bottom: 10px solid var(--walnut);
    box-shadow: inset 0 6px 20px rgb(0 0 0 / .22); }
  .wood + .wood { margin-top: 4px; }
  .wood .row { padding-bottom: 14px; }
  .lip { height: 10px; margin: 0 -16px; background: var(--grain), linear-gradient(rgb(146 96 61), var(--walnut) 28%, rgb(48 28 18)); box-shadow: 0 4px 6px rgb(0 0 0 / .4); }
  .allbtn { align-self: center; margin: 8px 0 12px; border: 1px solid var(--amp-border); border-radius: var(--amp-radius-pill); padding: 6px 16px; background: var(--amp-panel); color: var(--amp-text); font: 700 13px 'Libre Baskerville', Georgia, serif; cursor: pointer; }
  .shelf :global(.amp-btn), .shelf :global(.chip), .shelf .name { font-family: 'Libre Baskerville', Georgia, serif; }
  .offline-copy { margin-block: 1rem; overflow-wrap: anywhere; }
  .offline-copy :global(button) { min-height: 48px; max-width: 100%; white-space: normal; }
  .shelf { --shelf-ink: rgb(255 250 235); flex: 1 1 auto; min-width: 0; display: flex; flex-direction: column; gap: 14px; padding: 20px; }
  .top { display: flex; gap: 8px; flex-wrap: wrap; }
  .top :global(label) { flex: 1 1 220px; min-width: 0; }
  .chips { display: flex; gap: 8px; flex-wrap: wrap; }
  .activity { display: flex; flex-direction: column; gap: 6px; padding: 10px 12px; border-radius: var(--amp-radius); background: var(--amp-panel); }
  .act { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .act .what { display: flex; flex-direction: column; min-width: 0; }
  .act small { color: var(--amp-text-dim); }
  .dot { width: 8px; height: 8px; border-radius: 50%; background: var(--amp-accent); flex: none; animation: pulse 1.4s ease-in-out infinite; }
  @keyframes pulse { 50% { opacity: .3 } }
  @media (prefers-reduced-motion: reduce) { .dot { animation: none; } }
  .tools { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .sort { display: flex; align-items: center; gap: 8px; }
  .grow { flex: 1; }
  .count { font-size: 13px; }
  .series-head { display: flex; align-items: center; gap: 10px; }
  .tx { font-size: 12px; color: var(--amp-text-dim); }
  .srv { display: flex; flex-direction: column; gap: 10px; margin-top: 8px; }
  .srv-head { display: flex; align-items: flex-end; justify-content: space-between; gap: 10px; }
  .srv-head > div { display: flex; flex-direction: column; gap: 2px; }
  .srv-head h2 { margin: 0; }
  .sb { display: flex; flex-direction: column; gap: 6px; }
  .tx.running { color: var(--amp-accent); }
  .tx.failed { color: var(--amp-danger); }
  .row { display: flex; gap: 10px; overflow-x: auto; padding-bottom: 4px; scroll-snap-type: x mandatory; }

  .cont .t { display: flex; flex-direction: column; min-width: 0; font-size: 13px; color: var(--amp-text-muted); }
  .cont .t b { color: var(--amp-text); font-size: 14px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .grid > li, .book { min-width: 0; overflow-wrap: anywhere; }
  .grid { list-style: none; margin: 0; padding: 0; display: grid; grid-template-columns: repeat(auto-fill, minmax(150px, 1fr)); gap: 16px; }
  .book { width: 100%; display: flex; flex-direction: column; gap: 4px; padding: 0; border: 0; background: none; color: var(--amp-text); text-align: left; cursor: pointer; font: inherit; }
  .book:disabled { opacity: .5; cursor: default; }
  .cover { position: relative; display: grid; place-items: center; aspect-ratio: 1; width: 100%; border-radius: var(--amp-radius); background: linear-gradient(135deg, var(--amp-accent), var(--amp-accent-violet)); color: var(--amp-on-accent); font: 800 40px var(--amp-font-display); }
  .cover.sm { width: 56px; font-size: 22px; grid-row: span 1; }
  .cover.lg { width: 120px; flex: none; font-size: 48px; }
  .done { position: absolute; right: 6px; bottom: 6px; width: 24px; height: 24px; border-radius: 12px; display: grid; place-items: center; font-size: 13px; background: var(--amp-ok); color: var(--amp-on-accent); }
  .name { font-size: 14px; display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
  .by { font-size: 13px; color: var(--amp-text-muted); }
  .dim { font-size: 13px; color: var(--amp-text-dim); }
  .bar { display: block; height: 4px; border-radius: 2px; background: var(--amp-field); overflow: hidden; }
  .bar span { display: block; height: 100%; background: var(--amp-accent); }
  .bar.wide { flex: 1 1 120px; align-self: center; }
  .hits { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 4px; }
  .hits button { width: 100%; display: flex; flex-direction: column; gap: 2px; padding: 10px 12px; border: 0; border-radius: var(--amp-radius); background: var(--amp-panel); color: var(--amp-text); text-align: left; cursor: pointer; font: inherit; }
  .when { font-size: 12px; color: var(--amp-accent); font-weight: 600; }
  .said { font-size: 14px; }
  .back { align-self: flex-start; }
  .head { display: flex; gap: 16px; align-items: flex-start; }
  .meta { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 4px; }
  h1 { margin: 0; font-size: 26px; }
  .controls { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
  .big { display: inline-flex; align-items: center; gap: 8px; min-height: 44px; padding: 0 18px; }
  .sel { display: flex; align-items: center; gap: 6px; font-size: 13px; color: var(--amp-text-muted); }
  .sel select { padding: 6px 8px; font-size: 13px; }
  .tabs { display: flex; gap: 4px; border-bottom: 1px solid var(--amp-line); overflow-x: auto; }
  .tabs button { border: 0; background: none; color: var(--amp-text-muted); font: 600 14px var(--amp-font); padding: 10px 12px; border-bottom: 2px solid transparent; cursor: pointer; white-space: nowrap; }
  .tabs button.on { color: var(--amp-text); border-bottom-color: var(--amp-accent); }
  .list { list-style: none; margin: 0; padding: 0; }
  .list li { border-top: 1px solid var(--amp-line); }
  .list li > button:first-child { width: 100%; display: flex; gap: 12px; align-items: baseline; padding: 12px 6px; border: 0; background: none; color: var(--amp-text); text-align: left; cursor: pointer; font: inherit; }
  .list li.now > button { color: var(--amp-accent); }
  .list .n { width: 64px; flex: none; color: var(--amp-text-dim); font-variant-numeric: tabular-nums; font-size: 13px; }
  .list .t { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 4px; }
  .mark { display: flex; align-items: center; }
  .mark q { color: var(--amp-text-soft); font-style: italic; }
  .mine { color: var(--amp-text); }
  .x { flex: none; width: 36px; height: 36px; border: 0; border-radius: 10px; background: none; color: var(--amp-text-dim); cursor: pointer; }
  .read { display: flex; flex-direction: column; gap: 2px; font-size: 17px; line-height: 1.6; }
  .seg { border: 0; background: none; color: var(--amp-text-soft); text-align: left; padding: 4px 6px; border-radius: var(--amp-radius-sm); cursor: pointer; font: inherit; }
  .seg.now { color: var(--amp-text); background: var(--amp-selected); }
  .ts { font-size: 11px; color: var(--amp-text-dim); font-variant-numeric: tabular-nums; }
  .points { margin: 0; padding-left: 20px; }
  .calm { color: var(--amp-text-muted); padding: 10px 4px; display: flex; flex-direction: column; gap: 6px; align-items: flex-start; }
  .calm p { margin: 0; }
  .acts { display: flex; gap: 8px; flex-wrap: wrap; }
  .check { display: flex; gap: 8px; align-items: center; padding: 2px 0; }
  .link { background: none; border: 0; padding: 0; font: inherit; color: var(--amp-accent); text-decoration: underline; cursor: pointer; }
  textarea { resize: vertical; font: inherit; }
  @media (max-width: 720px) {
    .shelf { padding: 12px; gap: 10px; }
    .top h1.lib { font-size: clamp(21px, 6vw, 27px); }
    .top > :global(label) { order: 1; flex-basis: 100%; }
    .wood { gap: 8px; padding: 10px 10px 0; }
    .wood .lip { margin-top: -8px; }
    .shelfhead h2.lib { font-size: 18px; }
    .shelfhead { gap: 6px; }
    .shelfhead .tools.in { min-width: 0; flex-wrap: nowrap; overflow-x: auto; justify-content: flex-start; gap: 8px; }
    .shelfhead .tools.in > :global(button) { flex: none; }
    .sort select { max-width: 42vw; font-size: 12px; }
    .chips.kinds { order: -1; }
    .chips.kinds :global(button) { min-height: 44px; font-size: 12px; }
    .allbtn { margin: 0 0 6px; min-height: 44px; }
    .wood[aria-label="Continue listening"], .wood.allopen { background: none; border: 0; padding: 0; box-shadow: none; }
    .wood .row { flex-direction: column; overflow: visible; }
    .row .cont { min-width: 0; width: 100%; padding: 6px 0; border-bottom: 1px solid var(--amp-line); flex-basis: auto; }
    .cont .cover.sm { width: 48px; font-size: 0; }
    .cont .t .where { display: none; }
    .cont .t { gap: 3px; }
    .cont .t .bar { order: 1; }
    .strip { gap: 8px; }
    .sitem { width: 100%; }
    .sitem .st { flex: 1; max-width: none; }
    .ssep { display: none; }
    .sbtn { width: 44px; height: 44px; }
    .shelf:has(.allopen) > .top, .wood.allopen ~ .wood:not([aria-label="Volumes"]), .wood.allopen ~ .srv,
    .allopen > .shelfhead, .allopen > .chips.kinds, .allopen > .lip, .allopen > .allbtn,
    .allopen > :global(.shelfrow) { display: none; }
    .allhead { display: flex; align-items: center; gap: 6px; }
    .allhead button:first-child { border: 0; background: var(--amp-panel); color: var(--amp-text); width: 44px; height: 44px; font-size: 24px; border-radius: 8px; }
    .allhead span { color: var(--amp-text-muted); font-size: 12px; margin-right: auto; }
    .gfilters { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 6px; margin: 0 0 6px; }
    .gsearch, .gkinds { grid-column: 1 / -1; }
    .gfilters select { width: 100%; min-width: 0; padding: 0 4px; }
    .gsearch, .gchip, .gfilters select { height: 44px; }
    .grid.all { grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 12px 10px; }
    .grid.all .cover, .grid.all .name { font-size: 12px; }
    .grid.all .by { font-size: 11px; }
    .grid { grid-template-columns: repeat(auto-fill, minmax(120px, 1fr)); gap: 12px; }
    .cover.lg { width: 96px; }
    h1 { font-size: 22px; }
  }
</style>
