<script lang="ts">
  import Share from '../components/icq/Share.svelte'
  import { player } from '../lib/player.svelte'
  import { onMount } from 'svelte'
  import { dj } from '../lib/dj.svelte'
  import { Dialog, HoldButton, MenuButton, Pill, SearchField, type MenuItem } from '@amp/kit'
  import { call, listen, EngineError } from '../lib/engine'
  import { songInfos, type SongInfo, type SongLabel } from '../lib/songs'
  import { stationItem } from '../components/StationDialog.svelte'
  import { editSongItems, edits } from '../components/EditSong.svelte'
  import SmartEditor, { type Smart } from '../components/SmartEditor.svelte'
  import { librarySongs, markSeen, newSongIds, scoreSuggestions } from '../lib/suggest'
  import CrateSettings, { type AutoReset } from '../components/CrateSettings.svelte'
  import PeopleLists from '../components/PeopleLists.svelte'
  import SongPicker from '../components/library/SongPicker.svelte'
  import SongArt from '../components/library/SongArt.svelte'

  type Kind = 'playlist' | 'smart' | 'crate'
  interface Summary { station?: Smart['station'], id: string, name: string, smart: boolean, folder: string, kind?: Kind }
  type Repeat = 'off' | 'all' | 'one'
  type Energy = 'steady' | 'chill' | 'hype'
  interface Options { shuffle: boolean, repeat: Repeat, energy_style?: Energy }
  interface CrateInfo { entries: { type: 'Song' | 'Playlist', id: string, name?: string }[], played: Record<string, number>, play_limit: number, auto_reset: AutoReset, remaining: number, total: number }
  const kindOf = (l: Summary | null | undefined): Kind => l?.kind ?? (l?.smart ? 'smart' : 'playlist')
  interface Details { station?: Smart['station'], songs?: SongLabel[], playlist: Summary, song_ids: string[], filters: Smart['filters'], source?: Smart['source'], sort?: Smart['sort'], start?: Smart['start'], options?: Options, crate?: CrateInfo, update_available?: number, new_suggestions?: number }

  let playlistLocation = $state('all')
  const showLocal = $derived(playlistLocation === 'all' || playlistLocation === 'local')
  import { libraryPreview } from '../lib/profiles'
  let lists: Summary[] = $state(($libraryPreview.lists as Summary[]) ?? [])
  let added = $state(new Set<string>())
  let listVersion = 0
  let retry: ReturnType<typeof setTimeout>
  onMount(() => {
    let first = true
    const stop = libraryPreview.subscribe(data => {
      if (first) { first = false; return }
      if (!data.lists && !data.songs) { lists = []; selectedId = null; added = new Set(); void loadLists() }
    })
    return () => { listVersion++; clearTimeout(retry); stop() }
  })
  let { crates = false }: { crates?: boolean } = $props()
  let query = $state('')
  let selectedId: string | null = $state(null)
  let details: Details | null = $state(null)
  let rows: SongInfo[] = $state([])
  let status: 'loading' | 'slow' | 'ready' | 'missing' | 'error' = $state('loading')
  let problem = $state('')
  let dialog: 'partner' | 'visibility' | 'bulkVisibility' | 'choose' | 'new' | 'crate' | 'rename' | 'delete' | 'addlist' | 'crateset' | 'demo' | null = $state(null)
  let smartOpen = $state(false)
  let smartEdit: { id: string | null, value: Smart } | null = $state(null)
  let nameField = $state('')
  let busy = $state(false)
  let note = $state('')

  const visibleLists = $derived(lists.filter(l => (kindOf(l) === 'crate') === crates))
  const selected = $derived(visibleLists.find(l => l.id === selectedId) ?? null)
  const kind = $derived(kindOf(selected))

  // Shuffle and Repeat are saved with each list (issue 130). Until the engine stores them,
  // they're kept on this device so the choice still sticks.
  let opts: Options = $state({ shuffle: false, repeat: 'off' })
  const optKey = (id: string) => 'amp.list.opts.' + id
  function loadOpts(d: Details | null) {
    if (!d) return
    if (d.options) { opts = { ...d.options }; return }
    try { const v = JSON.parse(localStorage.getItem(optKey(d.playlist.id)) ?? 'null'); opts = v ?? { shuffle: false, repeat: 'off' } } catch { opts = { shuffle: false, repeat: 'off' } }
  }
  async function setOpts(next: Partial<Options>) {
    if (!selected) return
    opts = { ...opts, ...next }
    try { localStorage.setItem(optKey(selected.id), JSON.stringify(opts)) } catch { /* private mode */ }
    call('playlists', 'set_options', { id: selected.id, ...next }).catch(() => { /* older engine: kept on this device */ })
  }
  const REPEAT_NAME: Record<Repeat, string> = { off: 'Repeat off', all: 'Repeat all', one: 'Repeat one' }
  function cycleRepeat() {
    const order: Repeat[] = kind === 'smart' ? ['off', 'one'] : ['off', 'all', 'one']
    setOpts({ repeat: order[(order.indexOf(opts.repeat) + 1) % order.length] ?? 'off' })
  }

  // A big station on a network drive can keep the Playlists engine busy for a while,
  // and other requests wait behind it. Try the list again a few times before giving up.
  const slow = (e: unknown) => /timed out|busy/i.test((e as Error)?.message ?? '')
  let listTries = 0
  async function loadLists() {
    clearTimeout(retry)
    const version = ++listVersion
    const search = query.trim()
    try {
      const result = await call<Summary[]>('playlists', 'list', search ? { query: search } : {})
      if (version !== listVersion || search !== query.trim()) return
      if (!search) {
        const previous = $libraryPreview.lists as Summary[] | undefined
        if (previous) {
          const old = new Map(previous.map(l => [l.id, l]))
          added = new Set(result.filter(l => added.has(l.id) || JSON.stringify(old.get(l.id)) !== JSON.stringify(l)).map(l => l.id))
        }
        libraryPreview.update(data => ({ ...data, lists: result }))
      }
      lists = result
      status = 'ready'; listTries = 0
      if (!selectedId || !visibleLists.some(l => l.id === selectedId)) selectedId = (visibleLists.find(l => !isDemo(l)) ?? visibleLists[0])?.id ?? null
    } catch (e) {
      if (version !== listVersion) return
      if (e instanceof EngineError && e.code === 'denied') lists = []
      if (e instanceof EngineError && e.missing) status = 'missing'
      else if (slow(e) && listTries++ < 3) { status = 'slow'; retry = setTimeout(loadLists, 3000) }
      else { status = 'error'; problem = slow(e) ? 'Playlists are taking too long. The library may still be scanning.' : (e as Error).message }
    }
  }
  // Show songs a page at a time: looking up 20,000 titles at once kept the Library busy for minutes.
  const PAGE = 100
  let shown = $state(PAGE)
  let loadingRows = $state(false)
  async function more() {
    if (!details || loadingRows) return
    loadingRows = true
    const mine = ticket
    try {
      const ids = details.song_ids.slice(rows.length, shown + PAGE)
      const server = ids.every(id => id.startsWith('server:'))
      const next = await songInfos(ids, server ? [] : undefined)
      if (mine === ticket) {
        rows = [...rows, ...next]; shown += PAGE; note = ''
        if (server) void matchRows()
      }
    } catch (e) {
      if (mine === ticket) note = (e as Error).message
    } finally { if (mine === ticket) loadingRows = false }
  }
  let ticket = 0
  async function loadDetails(id: string | null) {
    const mine = ++ticket
    details = null; rows = []; shown = PAGE; note = ''; loadingRows = false
    if (!id) return
    try {
      const d = await call<Details>('playlists', 'get', { id })
      if (mine !== ticket) return
      details = d
      loadOpts(d)
      const ids = d.song_ids.slice(0, PAGE)
      if (ids.every(key => key.startsWith('server:'))) {
        const initial = await songInfos(ids, d.songs ?? [])
        if (mine !== ticket) return
        rows = initial
        if (rows.some(row => row.pending)) void matchRows()
      } else {
        const infos = await songInfos(ids, d.songs)
        if (mine === ticket) rows = infos
      }
    } catch (e) {
      if (mine === ticket) note = slow(e) ? 'The playlist request timed out.' : (e as Error).message
    }
  }

  let matching = $state(false)
  let matchVersion = 0
  async function matchRows() {
    if ((matching && matchVersion === ticket) || !details) return
    matchVersion = ticket
    const version = ticket
    const ids = rows.filter(row => row.missing || row.pending).map(row => row.id)
    if (!ids.length) return
    matching = true
    try {
      const found = new Map((await songInfos(ids)).map(row => [row.id, row]))
      if (ticket === version) rows = rows.map(row => found.get(row.id) ?? row)
    } catch (e) {
      if (ticket === version) note = (e as Error).message
    } finally { if (matchVersion === version) matching = false }
  }
  onMount(() => {
    let timer: ReturnType<typeof setTimeout>
    const stop = listen(['library.changed'], () => {
      clearTimeout(timer)
      timer = setTimeout(matchRows, 500)
    })
    return () => { clearTimeout(timer); stop() }
  })
  $effect(() => { void edits.revision; void loadDetails(selectedId) })
  $effect(() => { query; const t = setTimeout(loadLists, 200); return () => clearTimeout(t) })
  onMount(() => listen(['playlists.changed', 'playlists.update_available', 'playlists.suggestions_available'], a => {
    void loadLists()
    if ((a.data as { id?: string }).id === selectedId) void loadDetails(selectedId)
  }))

  async function act(fn: () => Promise<unknown>, done?: string) {
    busy = true; note = ''
    try { await fn(); if (done) note = done } catch (e) { note = (e as Error).message } finally { busy = false }
  }
  const play = () => selected && act(async () => {
    await player.playList({ id: selected.id, shuffle: opts.shuffle })
  })
  // Stations are saved lists: Update re-pulls their sources on request, even mid-mix (issue 128).
  const smartUpdate = () => selected && act(async () => {
    try {
      const r = await call<{ added: string[], removed: string[] }>('playlists', 'smart_update', { id: selected.id })
      note = r.added.length || r.removed.length ? `Updated: ${r.added.length} added, ${r.removed.length} removed.` : 'Already up to date.'
      void loadDetails(selected.id)
    } catch (e) { if (/unknown|method/i.test((e as Error).message)) throw new Error('Update comes with the next Playlists update. Stations stay live until then.'); throw e }
  })

  // Suggestions while building a list, and after new music arrives (issue 131).
  let sugg: { song_id: string, reason: string, info?: SongInfo }[] = $state([])
  let suggOk = $state(true)
  let suggNew = $state(false)
  // Until the engine has it, this screen works suggestions out from the library itself
  // (playlists and crates; a station's rules need the engine).
  let localNew = $state(0)
  async function loadSugg(id: string | null, newOnly = false) {
    sugg = []; localNew = 0; if (!id) return
    let r: { song_id: string, reason: string }[]
    try {
      r = await call<{ song_id: string, reason: string }[]>('playlists', 'suggest', { id, limit: 8, ...(newOnly ? { new_only: true } : {}) })
    } catch {
      const d = await waitDetails(id)
      if (!d || kindOf(d.playlist) === 'smart') { suggOk = false; return }
      const rows = await librarySongs()
      const fresh = newSongIds(rows)
      r = scoreSuggestions(rows, d.song_ids, newOnly ? { only: fresh } : {})
      if (newOnly) markSeen(rows)
      else localNew = fresh.size ? scoreSuggestions(rows, d.song_ids, { only: fresh, limit: 99 }).length : 0
    }
    const infos = await songInfos(r.map(x => x.song_id))
    if (id === selectedId) { sugg = r.map((x, i) => ({ ...x, info: infos[i] })); suggOk = true; suggNew = newOnly }
  }
  async function waitDetails(id: string): Promise<Details | null> {
    for (let i = 0; i < 40 && details?.playlist.id !== id; i++) await new Promise(res => setTimeout(res, 150))
    return details?.playlist.id === id ? details : null
  }
  $effect(() => { void loadSugg(selectedId) })
  const addSugg = (song: string) => selected && act(async () => {
    await call('playlists', 'add', { id: selected.id, song_ids: [song] })
    sugg = sugg.filter(x => x.song_id !== song)
  })

  // Issue 360 editor: the list's last song (for "Fits last song"), add from the picker, drag to reorder.
  let lastSong: { bpm: number | null, key: string | null } | null = $state(null)
  $effect(() => {
    const id = details?.song_ids.at(-1); lastSong = null
    if (!id) return
    let live = true
    call<{ preparation?: { bpm?: number | null, key?: string | null } }>('library', 'song', { id })
      .then(s => { if (live) lastSong = { bpm: s.preparation?.bpm ?? null, key: s.preparation?.key ?? null } }).catch(() => {})
    return () => { live = false }
  })
  const editable = $derived(!!selected && kind !== 'smart')
  const addSongs = (ids: string[]) => selected && editable ? act(async () => {
    await call('playlists', 'add', { id: selected.id, song_ids: ids })
    note = ids.length === 1 ? 'Added 1 song.' : `Added ${ids.length} songs.`
  }) : undefined
  let dragFrom: number | null = $state(null)
  let dropAt: number | null = $state(null)
  let dropping = $state(false)
  function rowDrop(e: DragEvent, to: number) {
    e.preventDefault(); dropAt = null; dropping = false
    const songs = e.dataTransfer?.getData('application/x-amp-songs')
    if (songs) { void addSongs(JSON.parse(songs)); return }
    const from = dragFrom; dragFrom = null
    if (from == null || from === to || !selected) return
    void act(() => call('playlists', 'move', { id: selected.id, from, to }))
  }
  function zoneDrop(e: DragEvent) {
    e.preventDefault(); dropping = false
    const songs = e.dataTransfer?.getData('application/x-amp-songs')
    if (songs) void addSongs(JSON.parse(songs))
  }
  interface Backup { state?: string, verified?: number, pending?: number, playlists?: number, id?: string }
  let backup = $state<Backup | null>(null)
  onMount(() => {
    void call<Backup>('library', 'backup_status').then(b => { backup ??= b }).catch(() => {})
    return listen(['library.backup'], a => { backup = a.data as Backup })
  })
  const sendToDj = () => act(async () => {
    if (!selected) return
    await dj.openManual(selected)
  })
  const sendToAi = () => act(async () => {
    if (selected) await dj.openAi(selected.id, kindOf(selected), opts.energy_style ?? 'steady')
  })
  const VIS: Record<string, string> = { private: '🔒 Private', unlisted: 'Unlisted', public: 'Public' }

  async function createCrate() {
    const name = nameField.trim(); if (!name) return
    await act(async () => {
      try { const r = await call<{ id: string }>('playlists', 'create_crate', { name }); selectedId = r.id; dialog = null; await loadLists() }
      catch (e) { if (/unknown|method/i.test((e as Error).message)) throw new Error('Crates come with the next Playlists update.'); throw e }
    })
  }
  const addList = (playlist_id: string) => selected && act(async () => { await call('playlists', 'crate_add_playlist', { id: selected.id, playlist_id }); dialog = null }, 'Added.')
  const resetPlays = () => selected && act(() => call('playlists', 'crate_reset', { id: selected.id }), 'Plays reset. Every song can play again.')
  function stationFromList() {
    if (!selected || kind === 'smart') return
    const source: Smart['source'] = kind === 'crate' ? { type: 'Crate', id: selected.id } : { type: 'Playlist', id: selected.id }
    smartEdit = { id: null, value: { name: selected.name + ' station', source, filters: [], sort: 'Auto', start: { type: 'Shuffle' } } }
    smartOpen = true
  }
  function editSmart() {
    if (!selected || !details) return
    smartEdit = { id: selected.id, value: { name: selected.name, station: details.station ?? details.playlist.station, source: details.source ?? { type: 'All' }, filters: details.filters ?? [], sort: details.sort ?? 'Auto', start: details.start ?? { type: 'Shuffle' } } }
    smartOpen = true
  }
  async function smartSaved(id: string) { smartOpen = false; smartEdit = null; selectedId = id; await loadLists(); void loadDetails(id) }
  async function create() {
    const name = nameField.trim(); if (!name) return
    await act(async () => { const r = await call<{ id: string }>('playlists', 'create', { name }); selectedId = r.id; dialog = null; await loadLists() })
  }
  // The sample station the library starts with. Opening it asks for a real name or removes it.
  const isDemo = (l: { id: string, name: string }) => (l.id === 'demo' || l.id.endsWith(':smart:demo')) && l.name === 'Demo'
  function pick(l: { id: string, name: string }) {
    added = new Set([...added].filter(id => id !== l.id))
    selectedId = l.id
    if (isDemo(l)) { nameField = ''; note = ''; dialog = 'demo' }
  }
  async function demoRename() {
    const name = nameField.trim(); if (!name || !selected) return
    await act(async () => { await call('playlists', 'rename', { id: selected.id, name }); dialog = null; await loadLists() })
  }
  function demoLater() { dialog = null; selectedId = lists.find(l => !isDemo(l))?.id ?? null }
  async function rename() {
    const name = nameField.trim(); if (!name || !selected) return
    await act(async () => { await call('playlists', 'rename', { id: selected.id, name }); dialog = null; await loadLists() })
  }
  let deleteAttempt = $state(0)
  async function remove() {
    if (!selected || busy) { deleteAttempt++; return }
    await act(async () => { await call('playlists', 'delete', { id: selected.id }); dialog = null; selectedId = null; await loadLists() })
    deleteAttempt++
  }
  type Target = { id:string, name:string }
  type Preview = { name:string, matched:number, missing:number, skipped:number, bytes:number, confirm:string }
  let targets = $state<Target[]>([])
  let target = $state<Target|null>(null)
  let preview = $state<Preview|null>(null)
  let visibility = $state('')
  let available = $state(new Set<string>())
  type DjPin = { offline: boolean, scope: string }
  let offlineDj = $state.raw<DjPin | null>(null)
  let pinRefresh = $state(0)
  $effect(() => {
    pinRefresh
    const list = details?.playlist
    offlineDj = null
    if (!list || !available.has('dj.ai.set_offline') || !available.has('dj.ai.offline_status')) return
    let current = true
    call<DjPin>('dj.ai', 'offline_status', { playlist_id: list.id, source_type: kindOf(list) })
      .then(result => { if (current && result.scope) offlineDj = result })
      .catch(() => { /* No toggle without a confirmed state. */ })
    return () => { current = false }
  })
  async function toggleOfflineDj() {
    const list = details?.playlist
    if (!list || offlineDj === null) return
    const pin = offlineDj
    const offline = !pin.offline
    try {
      await call('dj.ai', 'set_offline', {
        playlist_id: list.id, source_type: kindOf(list), offline, expected_scope: pin.scope
      })
    } catch (e) {
      if (offlineDj === pin) pinRefresh++
      throw e
    }
    if (details?.playlist === list && offlineDj === pin) {
      offlineDj = { ...pin, offline }
      note = offline ? 'Keeping DJ analysis on this device.' : 'DJ analysis will be released after the active session.'
    }
  }
  const canDj = $derived(available.has('dj.load') && available.has('dj.ai.start') && ((details as Details | null)?.song_ids.length ?? 0) > 0)
  let menuVersion = 0
  async function refreshActions(id:string|null) {
    const version = ++menuVersion
    targets = []; visibility = ''; available = new Set()
    try {
      const engines = await call<{id:string,state:string,methods:{name:string}[]}[]>('core','manifest')
      if (menuVersion !== version) return
      const methods = new Set(engines.filter(e => e.state === 'running').flatMap(e => e.methods.map(m => e.id + '.' + m.name)))
      available = methods
      if (!id) return
      if (methods.has('library.playlist_visibility') && methods.has('library.set_visibility')) {
        const v = await call<{visibility:string}>('library','playlist_visibility',{playlist:id})
        if (version === menuVersion) visibility = v.visibility
      }
      if (methods.has('server.playlist_targets') && methods.has('server.send_playlist')) {
        const peers = await call<Target[]>('server','playlist_targets',{playlist:id})
        if (version === menuVersion) targets = peers
      }
    } catch { /* Unavailable actions stay hidden. */ }
  }
  $effect(() => { void refreshActions(selectedId) })
  onMount(() => listen(['core.engines','server.partners'], () => { void refreshActions(selectedId) }))
  let bulkIds: string[] = $state([])
  let bulkLevel = $state('public')
  async function openBulkVisibility() {
    await act(async () => {
      const all = await call<Summary[]>('playlists', 'list', {})
      bulkIds = all.filter(l => !l.id.startsWith('circle:') && (crates ? kindOf(l) === 'crate' : kindOf(l) !== 'crate')).map(l => l.id)
      if (!bulkIds.length) throw new Error('No local lists to update.')
      bulkLevel = 'public'; dialog = 'bulkVisibility'
    })
  }
  async function applyBulkVisibility() {
    await act(async () => {
      const r = await call<{ changed: number }>('library', 'set_visibility', { playlists: bulkIds, visibility: bulkLevel })
      dialog = null
      await refreshActions(selectedId)
      note = `Visibility updated for ${r.changed} lists.`
    })
  }
  function setVisibility(level:string) {
    const playlist = selectedId
    dialog = null
    return act(async () => {
      await call('library','set_visibility',{playlist,visibility:level})
      await refreshActions(playlist)
    })
  }
  function sendToPartner(peer:Target, confirm?:string) {
    const playlist = selectedId
    return act(async () => {
      try {
        const result = await call<Preview & {state?:string}>('server','send_playlist',{partner:peer.id,playlist,confirm})
        if (dialog !== 'partner' || selectedId !== playlist) return
        if (confirm) {
          dialog = null
          note = result.state === 'queued' ? 'Queued for '+peer.name : 'Sent to '+peer.name
        } else { target = peer; preview = result }
      } catch (e) { dialog = null; throw e }
    })
  }
  const canSaveOffline = $derived.by(() => available.has('library.download_playlist') && !!details?.song_ids.some(id => id.startsWith('server:')))
  const saveOffline = () => act(async () => {
    if (!selected || !canSaveOffline) return
    await call('library', 'download_playlist', { playlist_id: selected.id })
    note = 'Saving server songs for offline listening.'
  })
  import { listMenu } from '../lib/listMenu'
  const listActions = $derived.by(() => listMenu(kind, {
    play,
    offline: canSaveOffline ? saveOffline : undefined,
    pin: offlineDj && (offlineDj.offline || details?.song_ids.length) ? () => act(toggleOfflineDj) : undefined,
    dj: canDj ? sendToDj : undefined,
    ai: canDj ? sendToAi : undefined,
    lab: available.has('lab.import_song') && details?.song_ids.length ? () => { if (selected) location.hash = '/lab/playlist/' + encodeURIComponent(selected.id) } : undefined,
    partner: targets.length ? () => { target = null; preview = null; dialog = 'partner' } : undefined,
    visibility: visibility ? () => { dialog = 'visibility' } : undefined,
    station: stationFromList,
    sources: kind === 'crate' ? () => { dialog = 'addlist' } : details ? editSmart : undefined,
    reset: resetPlays,
    settings: () => { dialog = 'crateset' },
    update: smartUpdate,
    rules: editSmart,
    rename: () => { nameField = selected?.name ?? ''; dialog = 'rename' },
    remove: () => { dialog = 'delete' },
  }, { busy, playable: !!details?.song_ids.length && details.crate?.remaining !== 0, pinned: offlineDj?.offline }))
  const rowMenu = (i: number): MenuItem[] => [
    { label: details?.playlist.smart ? 'Start with this song' : 'Play from here', onselect: () => act(() => details!.playlist.smart
      ? call('playlists', 'play', { id: selected!.id, start_song: details!.song_ids[i] })
      : player.playSongs(details!.song_ids, i)) },
    { label: 'Play next', onselect: () => act(() => call('player', 'enqueue', { ids: [details!.song_ids[i]], position: 'next' })) },
    ...(kind === 'smart' ? [] : [
      { label: 'Move up', divider: true, onselect: () => i > 0 && act(() => call('playlists', 'move', { id: selected!.id, from: i, to: i - 1 })) },
      { label: 'Move down', onselect: () => i < rows.length - 1 && act(() => call('playlists', 'move', { id: selected!.id, from: i, to: i + 1 })) },
      { label: kind === 'crate' ? 'Remove from crate' : 'Remove from playlist', danger: true, divider: true, onselect: () => act(() => call('playlists', 'remove', { id: selected!.id, positions: [i] })) },
    ] satisfies MenuItem[]),
    ...(rows[i].missing ? [] : [stationItem(rows[i].id, rows[i].title), ...editSongItems(rows[i].id)]),
  ]
</script>

<main class="screen">
  <aside class="lists" aria-label="Playlists">
    <div class="side-head"><span class="amp-label">{crates ? 'Your crates' : 'Your playlists'}</span>
      <button class="plus" aria-label="New playlist" aria-haspopup="dialog" onclick={() => { if (!showLocal) playlistLocation = 'local'; nameField = ''; dialog = 'choose' }}>+</button></div>
    {#if showLocal}
    {#if status === 'missing'}
      <p class="calm">The Playlists engine isn't in this build.</p>
    {:else if status === 'slow'}
      <p class="calm">Still loading playlists…</p>
    {:else if status === 'error'}
      <p class="amp-error">{problem} <button class="link" onclick={() => { listTries = 0; status = 'loading'; loadLists() }}>Try again</button></p>
    {:else if status === 'ready' && visibleLists.length === 0}
      <div class="calm"><b>No {crates ? 'crates' : 'playlists'} yet.</b><p>Press + to make one.</p></div>
    {/if}
    {#if available.has('library.set_visibility') && lists.length}<button class="amp-btn small" onclick={openBulkVisibility}>Bulk visibility</button>{/if}
    <ul data-part="list">
      {#each visibleLists as l (l.id)}
        <li><button class:current={l.id === selectedId} aria-current={l.id === selectedId ? 'true' : undefined} onclick={() => pick(l)}>
          <SongArt id={l.id} title={l.name} size={44} />
          <span class="name">{l.name}</span>{#if added.has(l.id)}<span class="tag">New</span>{/if}{#if kindOf(l) === 'smart'}<span class="tag smart">Station</span>{:else if /^likes?$/i.test(l.name)}<span class="tag like">♥</span>{/if}
        </button>
        {#if l.id === selectedId}
          <div class="phone-actions">
            {#if note && !dialog}<span role="status">{note}</span>{/if}
            <MenuButton label="Playlist options" title={l.name} items={listActions} size={36} tone="ghost" />
            {#if canDj}{@render energyPicker()}{/if}
            {#each listActions.filter(item => ['play','offline','dj','ai'].includes(item.key)) as item (item.key)}
              <button class={['amp-btn', { primary: item.key === 'ai' }]} disabled={item.disabled} onclick={() => item.onselect()}>{item.label}</button>
            {/each}
          </div>
        {/if}
        </li>
      {/each}
    </ul>
    {/if}
    <PeopleLists bind:location={playlistLocation} {query} canDj={available.has('dj.load') && available.has('dj.ai.start')} />
    {#if backup?.state && (backup.id || backup.verified || backup.pending || backup.playlists)}
      {@const good = backup.state === 'complete' || backup.state === 'up_to_date' || backup.state === 'done' || backup.state === 'ok'}
      <div class="backup" class:good role="status">
        <span class="dot" aria-hidden="true">{good ? '✓' : '…'}</span>
        <span><b>{good ? 'Backup up to date' : backup.state === 'uploading' ? 'Backing up' : backup.state === 'analyzing' ? 'Server analysing songs' : backup.state === 'checking' ? 'Checking backups' : 'Backup waiting for the server'}</b>
          {#if backup.verified}<small>{backup.verified.toLocaleString()} songs saved</small>{/if}</span>
      </div>
    {/if}
  </aside>

  {#if showLocal}
    <SongPicker last={lastSong} disabled={busy || !editable} onadd={ids => addSongs(ids)} />
  {/if}

  <section class="detail" data-part="detail" aria-label={selected?.name ?? 'Playlist'}>
    {#if !showLocal}
      <p class="calm">Play a backed-up playlist or copy it here to edit it.</p>
    {:else if selected}
      <header class="hero" style:--tile={`var(--amp-raised)`}>
        <div class="hero-art" aria-hidden="true"><SongArt id={selected.id} title={selected.name} size={300} /></div>
        <div class="head">
          <h1>{selected.name}</h1>
        </div>
      </header>
      <div class="meta">{details?.crate ? `${details.crate.remaining.toLocaleString()} of ${details.crate.total.toLocaleString()} left to play` : details ? `${details.song_ids.length.toLocaleString()} ${details.song_ids.length === 1 ? 'song' : 'songs'}` : note ? '' : 'Loading…'}</div>
      {#if kind === 'crate'}<div class="smart-how">Plays in order and marks each song played. Stops when every song has played.</div>{/if}
      <div class="actions">
        {#if visibility}<button class="ob" onclick={() => (dialog = 'visibility')}>{VIS[visibility] ?? visibility} ▾</button>{/if}
        {#if kind !== 'smart'}<button class="ob" onclick={stationFromList}>Make station</button>{/if}
        <button class="ob" disabled={busy || !details?.song_ids.length || details?.crate?.remaining === 0} onclick={() => play()} aria-label="Play {selected.name}">▶</button>
        {#if canDj}<div class="wide-energy">{@render energyPicker()}</div>{/if}
        <span class="wide-energy"><MenuButton label="Playlist options" title={selected.name} items={listActions} size={36} tone="ghost" /></span>
        {#if details && editable}<span class="autosave">Edits save automatically.</span>{/if}
      </div>
      {#if rows.some(row => row.missing || row.pending)}
        <button class="amp-btn small" disabled={matching} onclick={matchRows}>{matching ? 'Checking catalog…' : 'Refresh track details'}</button>
      {/if}
      {#if note}<p class="amp-help" role="status">{note}{#if !details} <button class="link" onclick={() => loadDetails(selectedId)}>Try again</button>{/if}</p>{/if}
      {#if kind === 'smart' && details?.update_available}
        <div class="banner" role="status"><span><b>{details.update_available} new {details.update_available === 1 ? 'song fits' : 'songs fit'}</b> this station.</span>
          <button class="amp-btn primary" disabled={busy} onclick={smartUpdate}>Update</button></div>
      {/if}
      {#if (details?.new_suggestions ?? localNew) && !suggNew}
        {@const n = details?.new_suggestions ?? localNew}
        <div class="banner" role="status"><span><b>{n} new {n === 1 ? 'song' : 'songs'}</b> in your library might fit here.</span>
          <button class="amp-btn" onclick={() => loadSugg(selectedId, true)}>Show</button></div>
      {/if}
      {#if details?.crate && details.crate.remaining === 0 && details.crate.total > 0}
        <div class="calm"><b>Every song in this crate has played.</b><p><button class="amp-btn" onclick={resetPlays}>Reset plays</button></p></div>
      {/if}
      {#if details && details.song_ids.length === 0 && kind === 'smart'}
        <div class="calm"><b>No songs match its rules.</b><p>Open ☰ › Edit rules… to loosen them, or analyse more songs.</p></div>
      {/if}
      <ol class="rows">
        {#each rows as r, i (i + r.id)}
          {@const plays = details?.crate?.played[r.id] ?? 0}
          <li class:missing={r.missing} class:played={details?.crate && plays >= details.crate.play_limit} class:over={dropAt === i}
            draggable={editable} ondragstart={e => { dragFrom = i; if (e.dataTransfer) { e.dataTransfer.effectAllowed = 'move'; e.dataTransfer.setData('text/plain', r.title) } }}
            ondragover={e => { if (editable) { e.preventDefault(); dropAt = i } }} ondragleave={() => { if (dropAt === i) dropAt = null }}
            ondrop={e => rowDrop(e, i)} ondragend={() => { dragFrom = null; dropAt = null }}>
            {#if editable}<span class="grip" aria-hidden="true">⠿</span>{:else}<span class="n">{i + 1}</span>{/if}
            <SongArt id={r.id} title={r.title} size={38} />
            <div class="t"><div class="title">{r.title}</div><div class="artist">{r.artist}</div></div>
            {#if details?.crate && plays > 0}<span class="plays">{plays >= details.crate.play_limit ? '✓ Played' : `Played ${plays}×`}</span>{/if}
            <MenuButton label="Options for {r.title}" title={r.title} subtitle={r.artist} items={rowMenu(i)} size={36} tone="ghost" />
          </li>
        {/each}
      </ol>
      {#if details && rows.length < details.song_ids.length}
        <div class="more"><span>Showing {rows.length.toLocaleString()} of {details.song_ids.length.toLocaleString()}</span>
          <button class="amp-btn" disabled={loadingRows || matching} onclick={more}>{loadingRows ? 'Loading…' : `Show ${Math.min(PAGE, details.song_ids.length - rows.length)} more`}</button></div>
      {/if}
      {#if editable}
        <div class="drop" class:hot={dropping} role="region" aria-label="Drop songs here"
          ondragover={e => { e.preventDefault(); dropping = true }} ondragleave={() => (dropping = false)} ondrop={zoneDrop}>
          Drop songs here, or press + on a song
        </div>
      {/if}
      {#if suggOk && sugg.length}
        <div class="sugg">
          <div class="amp-label">{suggNew ? 'New songs that might fit' : 'Suggested for this list'}</div>
          <ul>
            {#each sugg as x (x.song_id)}
              <li>
                <div class="t"><div class="title">{x.info?.title ?? 'A song'}</div><div class="artist">{x.reason}</div></div>
                <button class="amp-btn" disabled={busy} aria-label="Add {x.info?.title ?? 'song'}" onclick={() => addSugg(x.song_id)}>+ Add</button>
              </li>
            {/each}
          </ul>
        </div>
      {/if}
      <footer class="foot">
        <Share kind="list" id={selected.id} title={selected.name} />
        {#if targets.length}<button class="amp-btn" onclick={() => { target = null; preview = null; dialog = 'partner' }}>Share</button>{/if}
        {#each listActions.filter(item => ['dj','ai'].includes(item.key)) as item (item.key)}
          <button class={['amp-btn', { primary: item.key === 'ai' }]} disabled={item.disabled} onclick={() => item.onselect()}>{item.label}</button>
        {/each}
      </footer>
    {:else if status === 'ready' && visibleLists.length}
      <p class="calm">Pick a playlist.</p>
    {/if}
  </section>
</main>

<Dialog open={dialog === 'bulkVisibility'} title="Bulk visibility" onclose={() => (dialog = null)}>
  <p>Apply to all {bulkIds.length} {crates ? 'crates' : 'playlists and stations'} on this device, including ones outside the current search. Individual song permissions stay unchanged.</p>
  {#each ['private','unlisted','public'] as level}
    <button class="amp-btn" aria-pressed={bulkLevel === level} onclick={() => (bulkLevel = level)}>{level === bulkLevel ? '✓ ' : ''}{level === 'public' ? 'Public' : level === 'private' ? 'Private' : 'Unlisted'}</button>
  {/each}
  {#if note}<p class="amp-error">{note}</p>{/if}
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (dialog = null)}>Cancel</button>
    <button class="amp-btn primary" disabled={busy || !bulkIds.length} onclick={applyBulkVisibility}>Apply to {bulkIds.length} lists</button>
  {/snippet}
</Dialog>

<Dialog open={dialog === 'visibility'} title="Visibility" onclose={() => (dialog = null)}>
  <p>{selected?.name} · Sharing a list keeps each song’s own permissions.</p>
  {#each ['private','unlisted','public'] as level}
    <button class="amp-btn" aria-pressed={visibility === level} onclick={() => setVisibility(level)}>{level === visibility ? '✓ ' : ''}{level === 'private' ? 'Private' : level === 'unlisted' ? 'Unlisted' : 'Public'}</button>
  {/each}
</Dialog>

<Dialog open={dialog === 'partner'} title="Send to Partner" onclose={() => (dialog = null)}>
  {#if preview && target}
    <p>{selected?.name} → {target.name}</p>
    <p>{preview.matched} already there · {preview.missing} to copy ({(preview.bytes / 1048576).toFixed(1)} MB) · {preview.skipped} skipped</p>
    <button class="amp-btn primary" disabled={busy || !preview.confirm} onclick={() => sendToPartner(target!,preview!.confirm)}>Send</button>
  {:else}
    {#each targets as peer (peer.id)}
      <button class="amp-btn" disabled={busy} onclick={() => sendToPartner(peer)}>{peer.name}</button>
    {/each}
  {/if}
</Dialog>

<Dialog open={dialog === 'choose'} title="What would you like to create?" onclose={() => (dialog = null)}>
  <button class="amp-btn" onclick={() => (dialog = 'new')}>Playlist</button>
  <button class="amp-btn" onclick={() => { dialog = null; smartEdit = null; smartOpen = true }}>Station</button>
  <button class="amp-btn" onclick={() => (dialog = 'crate')}>Crate</button>
</Dialog>

<Dialog open={dialog === 'new' || dialog === 'crate' || dialog === 'rename'} title={dialog === 'new' ? 'New playlist' : dialog === 'crate' ? 'New crate' : 'Rename'} onclose={() => (dialog = null)}>
  <label class="amp-help" for="pl-name">Name</label>
  <input id="pl-name" class="amp-field" bind:value={nameField} maxlength="120"
    onkeydown={e => e.key === 'Enter' && (dialog === 'new' ? create() : dialog === 'crate' ? createCrate() : rename())} />
  {#if dialog === 'crate'}<p class="amp-help">A crate holds songs and whole playlists. It plays them in order, marks each one played, and stops when they've all played.</p>{/if}
  {#if note && dialog}<p class="amp-error">{note}</p>{/if}
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (dialog = null)}>Cancel</button>
    <button class="amp-btn primary" disabled={busy || !nameField.trim()} onclick={() => (dialog === 'new' ? create() : dialog === 'crate' ? createCrate() : rename())}>{dialog === 'rename' ? 'Rename' : 'Create'}</button>
  {/snippet}
</Dialog>

<SmartEditor open={smartOpen} initial={smartEdit?.value ?? null} editId={smartEdit?.id ?? null} {lists}
  onclose={() => { smartOpen = false; smartEdit = null }} onsaved={smartSaved} />

<Dialog open={dialog === 'addlist'} title="Crate sources" onclose={() => (dialog = null)}>
  {#if details?.crate?.entries?.some(e => e.type === 'Playlist')}
    <ul class="pick">
      {#each details.crate.entries as entry, index}
        {#if entry.type === 'Playlist'}
          <li>{lists.find(l => l.id === entry.id)?.name ?? entry.name ?? 'Unavailable'}
            <button class="amp-btn small" disabled={busy} onclick={() => act(async () => {
              if (!selected) return
              await call('playlists', 'remove', { id: selected.id, positions: [index] })
              dialog = null
            })}>Remove from crate</button>
          </li>
        {/if}
      {/each}
    </ul>
  {/if}
  <h3>Add a source</h3>
  <p class="amp-help">The crate plays the playlist's songs in order. Songs added to that playlist later are in the crate too.</p>
  <ul class="pick">
    {#each lists.filter(l => kindOf(l) !== 'crate') as l (l.id)}
      <li><button class="amp-btn" disabled={busy} onclick={() => addList(l.id)}>{l.name}{#if kindOf(l) === 'smart'} · Station{/if}</button></li>
    {:else}<li class="amp-help">No playlists yet.</li>{/each}
  </ul>
  {#if note}<p class="amp-error">{note}</p>{/if}
  {#snippet actions()}<button class="amp-btn" onclick={() => (dialog = null)}>Done</button>{/snippet}
</Dialog>

{#if selected && kind === 'crate'}
  <CrateSettings open={dialog === 'crateset'} id={selected.id} limit={details?.crate?.play_limit ?? 1} reset={details?.crate?.auto_reset ?? 'Off'}
    onclose={() => { dialog = null; void loadDetails(selectedId) }} />
{/if}

<Dialog open={dialog === 'demo'} title="Name this playlist or delete it" onclose={demoLater}>
  <p>Demo is a sample station that picks each next song by energy. Give it a name to keep it, or delete it.</p>
  <label class="amp-help" for="demo-name">New name</label>
  <input id="demo-name" class="amp-field" bind:value={nameField} maxlength="120" placeholder="e.g. Steady mix"
    onkeydown={e => e.key === 'Enter' && demoRename()} />
  {#if note && dialog}<p class="amp-error">{note}</p>{/if}
  {#snippet actions()}
    {#key deleteAttempt}<HoldButton label="Hold to delete" done="Deleting…" onconfirm={remove} />{/key}
    <button class="amp-btn primary" disabled={busy || !nameField.trim()} onclick={demoRename}>Keep with this name</button>
  {/snippet}
</Dialog>

<Dialog open={dialog === 'delete'} title={kind === 'smart' ? 'Delete station' : kind === 'crate' ? 'Delete crate' : 'Delete playlist'} onclose={() => (dialog = null)}>
  <p>Delete <b>{selected?.name}</b>? The songs stay in your library.</p>
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (dialog = null)}>Cancel</button>
    {#key deleteAttempt}<HoldButton label="Hold to delete" done="Deleting…" onconfirm={remove} />{/key}
  {/snippet}
</Dialog>

{#snippet energyPicker()}
  <label class="energy">DJ energy
    <select class="ob" disabled={busy} value={opts.energy_style ?? 'steady'} onchange={e => {
      const energy_style = e.currentTarget.value as Energy
      const id = selectedId
      void act(async () => {
        const saved = await call<Options>('playlists', 'set_options', { id, energy_style })
        if (selectedId === id) opts = saved
      })
    }}>
      <option value="chill">Chill</option>
      <option value="steady">Steady</option>
      <option value="hype">Hype</option>
    </select>
  </label>
{/snippet}

<style>
  .energy { display: flex; align-items: center; gap: 8px; }
  @media (max-width: 720px) { .wide-energy { display: none; } .energy { flex-basis: 100%; } }
  /* Issue 360 Library mockup, Playlists tab. */
  .tag { font-size: 12px; font-weight: 700; }
  .tag.smart { color: var(--amp-info-soft, var(--amp-info)); }
  .tag.like { color: var(--amp-danger); }
  .hero { height: 170px; border-radius: 14px; background: linear-gradient(0deg, var(--amp-bg) 0%, color-mix(in srgb, var(--amp-bg) 20%, transparent) 55%), linear-gradient(135deg, var(--amp-accent), color-mix(in srgb, var(--amp-danger) 70%, var(--amp-accent-pink)) 70%, var(--amp-bg-deep)) !important; display: flex !important; align-items: flex-end; padding: 16px !important; box-sizing: border-box; overflow: hidden; position: relative; }
  .hero .hero-art { position: absolute; inset: 0; opacity: .35; }
  .hero .hero-art :global(img) { width: 100% !important; height: 100% !important; }
  .hero .head { position: relative; }
  .hero h1 { margin: 0; font-size: 36px !important; font-weight: 800; line-height: 1; }
  .meta { font-size: 15px; color: var(--amp-text-2); }
  .ob { height: 36px; padding: 0 12px; border-radius: 8px; border: 1px solid var(--amp-text-2); background: transparent; color: var(--amp-text); font: inherit; font-weight: 600; cursor: pointer; }
  .autosave { margin-left: auto; color: var(--amp-text-soft); font-size: 13px; }
  .foot :global(.amp-btn) { flex: 1; height: 44px; }
  .screen { flex: 1 1 600px; min-width: 0; display: grid; grid-template-columns: 260px minmax(0, 1.25fr) minmax(320px, 1fr); align-items: start; gap: 20px; padding: 20px; }
  @media (max-width: 1280px) { .screen { grid-template-columns: 240px minmax(0, 1fr); } .detail { grid-column: 1 / -1; } }
  @media (max-width: 720px) { .screen { grid-template-columns: minmax(0, 1fr); padding: 12px; } }
  .side-head { display: flex; align-items: center; justify-content: space-between; }
  .phone-actions { display: none; }
  @media (max-width: 720px) {
    .phone-actions { display: flex; gap: 8px; flex-wrap: wrap; padding: 6px 0; }
    .phone-actions button { flex: 1; white-space: nowrap; }
  }
  .plus { width: 30px; height: 30px; border-radius: 8px; border: 1px solid var(--amp-border); background: none; color: var(--amp-text); font-size: 18px; cursor: pointer; }
  .plus:hover { border-color: var(--amp-accent); color: var(--amp-accent); }
  .people { margin-top: 10px; }
  .backup { display: flex; gap: 10px; align-items: center; padding: 12px; border-radius: var(--amp-radius-md); background: var(--amp-panel); border: 1px solid var(--amp-line); font-size: 13px; }
  .backup b { display: block; } .backup small { color: var(--amp-text-muted); }
  .backup .dot { width: 26px; height: 26px; border-radius: 50%; display: grid; place-items: center; background: var(--amp-raised); font-weight: 800; }
  .backup.good .dot { background: color-mix(in srgb, var(--amp-ok) 22%, transparent); color: var(--amp-ok); }
  .hero { position: relative; overflow: hidden; border-radius: var(--amp-radius-lg); min-height: 150px; display: flex; align-items: flex-end; padding: 18px; }
  .hero-art { position: absolute; inset: 0; opacity: .35; filter: blur(2px) brightness(.6); }
  .hero-art :global(*) { width: 100% !important; height: 100% !important; border-radius: 0; font-size: 0 !important; }
  .hero .head { position: relative; }
  .hero h1 { margin: 2px 0; font-size: 36px; font-weight: 800; line-height: 1.05; }
  .grip { width: 18px; color: var(--amp-text-dim); cursor: grab; text-align: center; }
  .rows li.over { box-shadow: inset 0 2px 0 var(--amp-accent); }
  .drop { padding: 18px; border: 2px dashed var(--amp-border); border-radius: var(--amp-radius-md); text-align: center; color: var(--amp-text-muted); font-size: 13px; }
  .drop.hot { border-color: var(--amp-accent); color: var(--amp-accent); }
  .foot { display: flex; gap: 8px; justify-content: flex-end; border-top: 1px solid var(--amp-line); padding-top: 12px; }
  .foot:empty { display: none; }
  .lists { min-width: 0; display: flex; flex-direction: column; gap: 10px; }
  .tools { display: flex; flex-wrap: wrap; gap: 8px; }
  .tools :global(label) { flex: 1 1 180px; min-width: 0; }
  ul { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 2px; }
  .lists ul > li > button {
    width: 100%; display: flex; align-items: center; gap: 8px; padding: 11px 12px; border: 0; border-radius: var(--amp-radius);
    background: none; color: var(--amp-text-soft); font: 600 15px var(--amp-font); text-align: left; cursor: pointer;
  }
  .lists ul > li > button:hover { background: var(--amp-raised-low); color: var(--amp-text); }
  .lists ul > li > button.current { background: var(--amp-selected); color: var(--amp-text); }
  .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .detail { min-width: 0; background: var(--amp-panel); border-radius: var(--amp-radius-lg); padding: 20px; display: flex; flex-direction: column; gap: 14px; }
  header { display: flex; align-items: center; gap: 16px; flex-wrap: wrap; }
  .cover { width: 88px; height: 88px; border-radius: 14px; display: grid; place-items: center; font: 800 36px var(--amp-font-display); color: var(--amp-on-accent); background: linear-gradient(135deg, var(--amp-accent), var(--amp-accent-violet)); }
  .head { flex: 1 1 200px; min-width: 0; }
  h1 { margin: 2px 0; font-size: 28px; }
  .actions { flex-wrap: wrap; }
  .opt { font-size: 13px; }
  .opt.on { border-color: var(--amp-accent); color: var(--amp-text); }
  .rows li.played .title, .rows li.played .artist { color: var(--amp-text-dim); }
  .plays { font-size: 12px; color: var(--amp-text-muted); white-space: nowrap; }
  .pick { display: flex; flex-direction: column; gap: 6px; max-height: 50vh; overflow: auto; }
  .pick button { width: 100%; text-align: left; }
  .banner { display: flex; align-items: center; justify-content: space-between; gap: 12px; flex-wrap: wrap; padding: 10px 12px; border-radius: var(--amp-radius); background: var(--amp-raised-low); border: 1px solid var(--amp-accent); }
  .sugg { display: flex; flex-direction: column; gap: 6px; margin-top: 8px; }
  .sugg ul { list-style: none; margin: 0; padding: 0; }
  .sugg li button { flex: none; }
  .sugg li { display: flex; align-items: center; gap: 12px; padding: 8px 6px; border-top: 1px solid var(--amp-line); }
  .smart-how { font-size: 13px; color: var(--amp-text-soft); }
  .meta { color: var(--amp-text-muted); font-size: 13px; }
  .actions { display: flex; gap: 8px; align-items: center; }
  .rows { list-style: none; margin: 0; padding: 0; }
  .more { display: flex; align-items: center; gap: 12px; padding: 12px 6px; font-size: 13px; color: var(--amp-text-dim); }
  .link { background: none; border: 0; padding: 0; font: inherit; color: var(--amp-accent); text-decoration: underline; cursor: pointer; }
  .rows li { display: flex; align-items: center; gap: 12px; padding: 8px 6px; border-top: 1px solid var(--amp-line); }
  .rows li.missing .title { color: var(--amp-danger); }
  .n { width: 26px; text-align: right; color: var(--amp-text-dim); font-size: 13px; font-variant-numeric: tabular-nums; }
  .t { flex: 1; min-width: 0; }
  .title { font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .artist { font-size: 13px; color: var(--amp-text-muted); }
  .calm { color: var(--amp-text-muted); padding: 8px 4px; }
  .calm p { margin: 4px 0 0; }
</style>
