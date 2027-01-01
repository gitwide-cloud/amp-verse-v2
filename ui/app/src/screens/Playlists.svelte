<script lang="ts">
  import SongVersions from '../components/library/SongVersions.svelte'
  import { player } from '../lib/player.svelte'
  import { onMount } from 'svelte'
  import { dj } from '../lib/dj.svelte'
  import { Dialog, HoldButton, MenuButton, type MenuItem } from '@amp/kit'
  import { call, listen, EngineError } from '../lib/engine'
  import { songInfos, type SongInfo, type SongLabel } from '../lib/songs'
  import { stationItem } from '../components/StationDialog.svelte'
  import { editSongItems, edits } from '../components/EditSong.svelte'
  import SmartEditor, { type Smart } from '../components/SmartEditor.svelte'
  import { addHit } from '../lib/radio.svelte'
  import { djSourceRows } from '../lib/djSources'
  import type { SongRow as Meta } from '@amp/api/library'
  import { librarySongs, markSeen, newSongIds, scoreSuggestions } from '../lib/suggest'
  import CrateSources from '../components/CrateSources.svelte'
  import CrateSettings, { type AutoReset } from '../components/CrateSettings.svelte'
  import PeopleLists from '../components/PeopleLists.svelte'
  import SongPicker from '../components/library/SongPicker.svelte'
  import SongArt from '../components/library/SongArt.svelte'

  type Kind = 'playlist' | 'smart' | 'crate'
  interface Summary { station?: Smart['station'], id: string, name: string, smart: boolean, folder: string, kind?: Kind }
  type Repeat = 'off' | 'all' | 'one'
  import { vibeFor, vibeGroups, type Style } from '../lib/vibes'
  interface Options { shuffle: boolean, repeat: Repeat, energy_style?: Style }
  interface CrateInfo { entries: { type: 'Song' | 'Playlist', id: string, name?: string }[], played: Record<string, number>, play_limit: number, auto_reset: AutoReset, remaining: number, total: number }
  const kindOf = (l: Summary | null | undefined): Kind => l?.smart ? 'smart' : l?.kind ?? 'playlist'
  interface Details { generated_at?:number|null, generation_pending?:boolean, source_folders?:string[], station?: Smart['station'], songs?: SongLabel[], playlist: Summary, song_ids: string[], filters: Smart['filters'], source?: Smart['source'], sort?: Smart['sort'], start?: Smart['start'], options?: Options, crate?: CrateInfo, update_available?: number, new_suggestions?: number }

  import PlaylistRow from '../components/library/PlaylistRow.svelte'
  let editing = $state(false), adding = $state(false)
  import { libraryPreview } from '../lib/profiles'
  let lists: Summary[] = $state(($libraryPreview.lists as Summary[]) ?? [])
  let added = $state(new Set<string>())
  let listVersion = 0
  let retry: ReturnType<typeof setTimeout>
  onMount(() => {
    let first = true
    const deep = location.hash.match(/^#\/library\/(?:playlists|stations)\/([^/]+)$/)
    if (deep?.[1] === 'new') dialog = 'new'
    else if (deep) {
      try { selectedId = decodeURIComponent(deep[1]); editing = true } catch { selectedId = null }
    }
    const crateLink = '#/library/crates/'
    if (crates && location.hash.startsWith(crateLink)) {
      const id = location.hash.slice(crateLink.length)
      if (/^crate%3A[\w-]+$/i.test(id)) {
        selectedId = decodeURIComponent(id)
        editing = true
        history.replaceState(history.state, '', '#/library/crates')
      }
    }
    const stop = libraryPreview.subscribe(data => {
      if (first) { first = false; return }
      if (!data.lists && !data.songs) { lists = []; selectedId = null; added = new Set(); void loadLists() }
    })
    return () => { listVersion++; clearTimeout(retry); stop() }
  })
  let { stations = false, crates = false }: { stations?: boolean, crates?: boolean } = $props()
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

  const visibleLists = $derived(lists.filter(l => stations ? kindOf(l) === 'smart' : (kindOf(l) === 'crate') === crates))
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
        if (JSON.stringify(previous) !== JSON.stringify(result)) libraryPreview.update(data => ({ ...data, lists: result }))
      }
      if (JSON.stringify(lists) !== JSON.stringify(result)) lists = result
      status = 'ready'; listTries = 0
      if (selectedId && !visibleLists.some(l => l.id === selectedId)) { selectedId = null; editing = adding = false }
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
    await player.playList({ id: selected.id }, kindOf(selected), selected.name)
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
  let fitsLast=$state(false),sendingToDj=$state(false),sortBy=$state('Custom')
  let metadata=$state.raw<Map<string,Meta>>(new Map())
  const ordered=$derived.by(()=>{
    const items=rows.map((r,i)=>({r,i,m:metadata.get(r.id)}))
    if(sortBy==='Custom')return items
    return items.sort((a,b)=>sortBy==='Genre'?(a.m?.genre??'').localeCompare(b.m?.genre??''):sortBy==='Energy'?(b.m?.energy??0)-(a.m?.energy??0):(a.m?.bpm??999)-(b.m?.bpm??999))
  })
  let suggestionTicket=0
  let searching=$state(false)
  let suggNew = $state(false)
  let localNew = $state(0)
  async function loadSugg(id:string|null,newOnly=false,refresh=false){
    const v=++suggestionTicket
    sugg=[];localNew=0
    const d=details
    if(!id||!d||d.playlist.id!==id||kindOf(d.playlist)==='smart'){searching=false;return}
    searching=true
    const last=fitsLast
    try{
      const pool=[...await librarySongs(refresh)]
      const known=new Set(pool.map(r=>r.id))
      const missing=d.song_ids.filter(k=>!known.has(k)).slice(-100)
      if(missing.length)pool.push(...await djSourceRows<Meta>(missing))
      if(v!==suggestionTicket)return
      metadata=new Map((pool as Meta[]).map(r=>[r.id,r]))
      const fresh=newSongIds(pool)
      const results=scoreSuggestions(pool,d.song_ids,{last,only:newOnly?fresh:undefined})
      if(newOnly)markSeen(pool)
      else localNew=fresh.size?scoreSuggestions(pool,d.song_ids,{only:fresh,limit:99}).length:0
      const infos=await songInfos(results.map(r=>r.song_id))
      if(v===suggestionTicket){sugg=results.map((x,i)=>({...x,info:infos[i]}));suggNew=newOnly}
    }catch(e){if(v===suggestionTicket)note=(e as Error).message}
    finally{if(v===suggestionTicket)searching=false}
  }
  $effect(()=>{void loadSugg(editing?selectedId:null)})
  const addSugg=(song:string)=>selected&&act(async()=>{
    const id=selected.id
    await call('playlists','add',{id,song_ids:[song]})
    if(id===selectedId)await loadDetails(id)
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
    const id = selected.id
    await call('playlists', 'add', { id, song_ids: ids })
    if (crates && selectedId === id) await loadDetails(id)
    note = ids.length === 1 ? 'Added 1 song.' : `Added ${ids.length} songs.`
  }) : undefined
  let dragFrom: number | null = $state(null)
  let dropAt: number | null = $state(null)
  let dropping = $state(false)
  function rowDrop(e: DragEvent, to: number) {
    e.preventDefault(); dropAt = null; dropping = false
    const songs = e.dataTransfer?.getData('application/x-amp-songs')
    if (songs) { void addSongs(JSON.parse(songs)); return }
    if (!canReplace) return
    const from = dragFrom; dragFrom = null
    if (from == null || from === to || !selected) return
    void act(() => call('playlists', 'move', { id: selected.id, from, to }))
  }
  function zoneDrop(e: DragEvent) {
    e.preventDefault(); dropping = false
    const songs = e.dataTransfer?.getData('application/x-amp-songs')
    if (songs) void addSongs(JSON.parse(songs))
  }
  const sendToDj = () => act(async () => {
    if (!selected) return
    await dj.openManual(selected)
  })
  const sendToAi = () => act(async () => {
    const list = selected
    if (!list) return
    const settings = details?.playlist.id === list.id ? opts
      : kindOf(list) === 'smart' ? undefined
      : (await call<Details>('playlists', 'get', { id: list.id })).options
    await dj.openAi(list.id, kindOf(list), settings ? vibeFor(settings.energy_style).id : dj.prefs.style)
  })
  const VIS: Record<string, string> = { private: '🔒 Private', unlisted: 'Unlisted', public: 'Public' }

  async function createCrate() {
    const name = nameField.trim(); if (!name) return
    await act(async () => {
      try {
        const r = await call<{ id: string }>('playlists', 'create_crate', { name })
        dialog = null
        if (!crates) {
          location.hash = '#/library/crates/' + encodeURIComponent(r.id)
          return
        }
        query = ''; editing = true; adding = false; selectedId = r.id
        await loadLists()
      }
      catch (e) { if (/unknown|method/i.test((e as Error).message)) throw new Error('Crates come with the next Playlists update.'); throw e }
    })
  }
  const generated = $derived.by(() => details?.generated_at != null)
  const hasSources = $derived.by(() => !!(details?.crate?.entries.length || details?.source_folders?.length))
  let generating = $state(false)
  async function generateCrate() {
    if (!selected || !details?.crate || busy) return
    const id = selected.id
    const updating = generated
    generating = true
    try {
      await act(async () => {
        const result = await call<{total:number}>('playlists','crate_generate',{id})
        if (selectedId !== id) return
        await loadDetails(id)
        if (selectedId === id && !note) note = (updating ? 'Updated' : 'Generated') + ' · ' + result.total.toLocaleString() + (result.total === 1 ? ' song' : ' songs')
      })
    } finally { generating = false }
  }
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
  async function smartSaved(id: string) { smartOpen = false; smartEdit = null; query = ''; editing = true; selectedId = id; await loadLists(); void loadDetails(id) }
  async function create() {
    const name = nameField.trim(); if (!name) return
    await act(async () => { const r = await call<{ id: string }>('playlists', 'create', { name }); query = ''; editing = true; adding = false; selectedId = r.id; dialog = null; await loadLists() })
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
  function demoLater() { dialog = null; editing = false; selectedId = null }
  async function rename() {
    const name = nameField.trim(); if (!name || !selected) return
    await act(async () => { await call('playlists', 'rename', { id: selected.id, name }); dialog = null; await loadLists() })
  }
  let deleteAttempt = $state(0)
  async function remove() {
    if (!selected || busy) { deleteAttempt++; return }
    await act(async () => { await call('playlists', 'delete', { id: selected.id }); dialog = null; editing = adding = false; selectedId = null; await loadLists() })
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
  const playable = $derived.by(() => kind === 'smart' || (details?.playlist.id === selectedId && !!details?.song_ids.length && details.crate?.remaining !== 0))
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
      bulkIds = all.filter(l => !l.id.startsWith('circle:') && (stations ? kindOf(l) === 'smart' : crates ? kindOf(l) === 'crate' : kindOf(l) === 'playlist')).map(l => l.id)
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
  import { libraryMenu } from '../lib/libraryActions'
  import { listMenu } from '../lib/listMenu'
  const listActions = $derived.by(() => listMenu(kind, {
    play,
    offline: canSaveOffline ? saveOffline : undefined,
    pin: offlineDj && (offlineDj.offline || details?.song_ids.length) ? () => act(toggleOfflineDj) : undefined,
    dj: playable && available.has('dj.load') ? sendToDj : undefined,
    ai: playable && available.has('dj.ai.start') ? sendToAi : undefined,
    lab: available.has('lab.import_song') && details?.song_ids.length ? () => { if (selected) location.hash = '/lab/playlist/' + encodeURIComponent(selected.id) } : undefined,
    partner: targets.length ? () => { target = null; preview = null; dialog = 'partner' } : undefined,
    visibility: visibility ? () => { dialog = 'visibility' } : undefined,
    station: stationFromList,
    sources: kind === 'crate' ? () => { dialog = 'addlist' } : details ? editSmart : undefined,
    reset: resetPlays,
    settings: () => { dialog = 'crateset' },
    update: kind !== 'crate' ? smartUpdate : (generated || hasSources) ? generateCrate : undefined,
    rules: editSmart,
    rename: () => { nameField = selected?.name ?? ''; dialog = 'rename' },
    remove: () => { dialog = 'delete' },
  }, { busy, generated, playable, pinned: offlineDj?.offline },
    selected ? { target: { playlist_id: selected.id, source_type: kind }, say: msg => note = msg } : undefined))
  let picking = $state<{list:string, index:number, song:typeof rows[number]} | null>(null)
  // A crate can expand one playlist into many rows. Only direct song entries
  // can safely use the displayed row index as a replace_song position.
  function directSongSlots(list: Details | null): boolean {
    if (!list) return false
    return !list.crate || (list.generated_at == null && !list.source_folders?.length && list.crate.entries.length === list.song_ids.length &&
      list.crate.entries.every((entry,i) => entry.type === 'Song' && entry.id === list.song_ids[i]))
  }
  const canReplace = $derived(editable && directSongSlots(details))
  function chooseVersion(song_id:string) {
    const slot = picking
    picking = null
    if (!slot || selected?.id !== slot.list || rows[slot.index]?.id !== slot.song.id || !canReplace) return
    void act(async () => {
      await call('playlists','replace_song',{id:slot.list,position:slot.index,song_id})
      if (selected?.id === slot.list) await loadDetails(slot.list)
    }, 'Version updated.')
  }
  const rowMenu = (i: number): MenuItem[] => libraryMenu([
    { label: details?.playlist.smart ? 'Start with this song' : 'Play from here', onselect: () => act(() => details!.playlist.smart
      ? call('playlists', 'play', { id: selected!.id, start_song: details!.song_ids[i] })
      : player.playSongs(details!.song_ids, i)) },
    { label: 'Play next', onselect: () => act(() => call('player', 'enqueue', { ids: [details!.song_ids[i]], position: 'next' })) },
    ...(!canReplace ? [] : [
      { label: 'Move up', divider: true, onselect: () => i > 0 && act(() => call('playlists', 'move', { id: selected!.id, from: i, to: i - 1 })) },
      { label: 'Move down', onselect: () => i < rows.length - 1 && act(() => call('playlists', 'move', { id: selected!.id, from: i, to: i + 1 })) },
      { label: kind === 'crate' ? 'Remove from crate' : 'Remove from playlist', danger: true, divider: true, onselect: () => act(() => call('playlists', 'remove', { id: selected!.id, positions: [i] })) },
    ] satisfies MenuItem[]),
    ...(rows[i].missing ? [] : [stationItem(rows[i].id, rows[i].title), ...editSongItems(rows[i].id)]),
  ], rows[i].missing ? undefined : { target: { song_id: rows[i].id }, say: msg => note = msg, busy })
</script>

<main class="screen" class:building={editing && !!selected && editable && !adding} class:split={editing && adding && editable}>
  <aside class="lists" class:collapsed={editing && !!selected} aria-label="Browse lists">
    <div class="searchbar">
      <input type="search" class="amp-field" placeholder={stations ? 'Search stations' : crates ? 'Search crates' : 'Search playlists'} aria-label="Search lists" bind:value={query}/>
      {#if available.has('library.set_visibility')}<button class="amp-btn" disabled={busy} onclick={openBulkVisibility}>Bulk visibility</button>{/if}
      <button class="amp-btn primary" onclick={() => { nameField = ''; if (stations) { smartEdit = null; smartOpen = true } else dialog = crates ? 'crate' : 'choose' }}>+ New</button>
    </div>
    <PeopleLists {crates} {stations} oncopy={() => void loadLists()} localIds={visibleLists.map(l => l.id)} {query} canDj={available.has('dj.load') && available.has('dj.ai.start')}>
      {#snippet children(replaced)}
      {#if status === 'missing'}<p>Playlists are unavailable.</p>
      {:else if status === 'slow'}<p>Loading playlists…</p>
      {:else if status === 'error'}<p class="amp-error">{problem} <button class="link" onclick={() => { listTries = 0; loadLists() }}>Try again</button></p>
      {/if}
      {#each visibleLists.filter(l => !replaced.has(l.id)) as l (l.id)}
        <PlaylistRow id={l.id} name={l.name} source={kindOf(l) === 'smart' ? 'Station' : ''}
          badge={crates ? 'C' : 'P'} fresh={added.has(l.id)} disabled={busy}
          empty={kindOf(l) !== 'smart' && details?.playlist.id === l.id && !details.song_ids.length}
          play={() => act(() => player.playList({ id:l.id }, kindOf(l), l.name))}
          edit={() => { pick(l); editing = true; adding = false }}
          prepare={() => { selectedId = l.id }}
          more={selectedId === l.id ? listActions.filter(a => a.key !== 'play') : []}/>
      {/each}
      {/snippet}
    </PeopleLists>
    {#if note && !dialog}<p role="status">{note}</p>{/if}
  </aside>
  {#if editing && selected}
  <section class="detail" data-part="detail" aria-label={selected.name}>
    <button class="back" onclick={() => { editing = adding = false; selectedId = null }}>← {crates ? 'Crates' : 'Playlists'}</button>
    <PlaylistRow id={selected.id} name={selected.name} source="" badge={crates ? 'C' : 'P'}
      disabled={busy} empty={(kind !== 'smart' && !details?.song_ids.length) || details?.crate?.remaining === 0}
      play={play} edit={() => { nameField = selected?.name ?? ''; dialog = 'rename' }}
      more={listActions.filter(a => a.key !== 'play' && a.key !== 'rename')}/>
      <div class="meta">{details?.crate ? `${details.crate.remaining.toLocaleString()} of ${details.crate.total.toLocaleString()} left to play` : details ? `${details.song_ids.length.toLocaleString()} ${details.song_ids.length === 1 ? 'song' : 'songs'}` : note ? '' : 'Loading…'}</div>
      {#if kind === 'crate'}
        <div class="smart-how" role="status">
          {#if generating}Building the crate from its sources…
          {:else if details?.generation_pending}Sources changed. Update to refresh the playable songs.
          {:else if details?.generated_at}Last generated {new Date(details.generated_at * 1000).toLocaleString()}. Update to check for new music.
          {:else if hasSources}Preview · Generate to save this selection.
          {:else if details}Choose files, folders, playlists or stations to build the crate.{/if}
        </div>
      {/if}
      <div class="actions">
        {#if visibility}<button class="ob" onclick={() => (dialog = 'visibility')}>{VIS[visibility] ?? visibility} ▾</button>{/if}
        {#if kind === 'crate'}
          <button class="amp-btn" disabled={busy || !details?.crate} onclick={() => dialog = 'addlist'}>Sources</button>
          <button class="amp-btn primary" disabled={busy || !details?.crate || (!generated && !hasSources)} onclick={generateCrate}>
            {generated ? 'Update' : 'Generate'}
          </button>
        {/if}
        {#if editable}<button class="amp-btn" class:primary={kind !== 'crate'} onclick={() => adding = !adding}>{adding ? "Close picker" : "+ Add songs"}</button>{/if}
        {#if details}<div class="wide-energy">{@render energyPicker()}</div>{/if}
        {#if details && editable && !crates}<span class="autosave">Edits save automatically.</span>{/if}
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
      {#if editable}
        <div class="searchbar">
          <select class="amp-field" aria-label="Display order" bind:value={sortBy}>
            {#each ['Custom','Energy','Genre','BPM'] as order}<option value={order}>View · {order}</option>{/each}
          </select>
          <button class="amp-btn primary" disabled={!playable} onclick={()=>sendingToDj=true}>Send to DJ</button>
        </div>
      {/if}
      <ol class="rows">
        {#each ordered as {r,i,m} (i + r.id)}
          {@const plays = details?.crate?.played[r.id] ?? 0}
          <li class:missing={r.missing} class:played={details?.crate && plays >= details.crate.play_limit} class:over={dropAt === i}
            draggable={canReplace && sortBy==='Custom'} ondragstart={e => { dragFrom = i; if (e.dataTransfer) { e.dataTransfer.effectAllowed = 'move'; e.dataTransfer.setData('text/plain', r.title) } }}
            ondragover={e => { if (canReplace) { e.preventDefault(); dropAt = i } }} ondragleave={() => { if (dropAt === i) dropAt = null }}
            ondrop={e => sortBy==='Custom' && rowDrop(e, i)} ondragend={() => { dragFrom = null; dropAt = null }}>
            {#if canReplace}<span class="grip" aria-hidden="true">⠿</span>{:else}<span class="n">{i + 1}</span>{/if}
            <SongArt id={r.id} title={r.title} size={38} />
            {#if selected && canReplace && !r.missing && !r.pending}
              <button class="t version" disabled={busy} aria-label="Choose a version of {r.title}" onclick={() => picking = {list:selected!.id,index:i,song:r}}><span class="title">{r.title}</span><span class="artist">{r.artist} · Versions ›</span></button>
            {:else}
            <div class="t"><div class="title">{r.title}</div><div class="artist">{r.artist}</div></div>{/if}
            {#if details?.crate && plays > 0}<span class="plays">{plays >= details.crate.play_limit ? '✓ Played' : `Played ${plays}×`}</span>{/if}
            {#if m?.bpm || m?.key}<small class="metrics">{m.bpm?Math.round(m.bpm):''} {m.key??''}</small>{/if}
            {#if canReplace}<button class="unlink" aria-label="Remove {r.title} from this collection" disabled={busy} onclick={()=>act(()=>call('playlists','remove',{id:selected!.id,positions:[i]}))}>×</button>{/if}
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
  </section>
      {#if editable && !adding}
        <section class="sugg" aria-label="Genius Suggestions">
          <div class="searchbar"><strong>Genius Suggestions</strong><button class="amp-btn small" onclick={()=>loadSugg(selectedId,false,true)}>Refresh</button></div>
          <div class="searchbar">
            <button class="amp-btn small" class:primary={!fitsLast} onclick={()=>fitsLast=false}>Overall fit</button>
            <button class="amp-btn small" class:primary={fitsLast} disabled={!details?.song_ids.length} onclick={()=>fitsLast=true}>Fits last track</button>
          </div>
          {#if searching}<p>Finding matches…</p>{:else if !sugg.length}<p>No matches yet.</p>{/if}
          <div class="amp-label">{suggNew ? 'New songs that might fit' : 'Suggested for this list'}</div>
          <ul>
            {#each sugg as x (x.song_id)}
              <li>
                <div class="t"><div class="title">{x.info?.title ?? 'A song'}</div><div class="artist">{x.reason}</div></div>
                <button class="amp-btn small" disabled={busy} aria-label={'Preview '+x.info?.title} onclick={()=>act(()=>call('player','preview',{song:x.song_id,from:0}),'Playing a five-second preview.')}>▶</button>
                <button class="amp-btn small" disabled={busy} aria-label={'Add '+x.info?.title} onclick={()=>addSugg(x.song_id)}>＋</button>
                <button class="amp-btn small" disabled={busy} aria-label={'Find another version for '+x.info?.title} onclick={()=>act(()=>addHit(x.song_id),'Choose a missing version')}>🔥</button>
              </li>
            {/each}
          </ul>
        </section>
      {/if}
  {#if adding && editable}
    <section class="pickerbox">
      {#if note}<p role="status">{note}</p>{/if}
      <div class="searchbar"><strong>{crates ? "Add library files" : "Add songs"} to “{selected.name}”</strong><button class="amp-btn" aria-label="Close song picker" onclick={() => adding = false}>×</button></div>
      <SongPicker files={crates} last={lastSong} disabled={busy || !editable} onadd={ids => addSongs(ids)} />
    </section>
  {/if}
  {/if}
</main>

<Dialog open={sendingToDj} title="Send to AMPDJ" onclose={()=>sendingToDj=false}>
  <button class="amp-btn" onclick={()=>{sendingToDj=false;void sendToDj()}}>Manual DJ</button>
  <button class="amp-btn primary" onclick={()=>{sendingToDj=false;void sendToAi()}}>DJ AI</button>
</Dialog>
<Dialog open={dialog === 'bulkVisibility'} title="Bulk visibility" onclose={() => (dialog = null)}>
  <p>Apply to all {bulkIds.length} {stations ? 'stations' : crates ? 'crates' : 'playlists'} on this device, including ones outside the current search. Individual song permissions stay unchanged.</p>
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
  {#if dialog === 'crate'}<p class="amp-help">Choose files, folders, playlists and stations, then generate a crate. It tracks plays and stops when all songs have played.</p>{/if}
  {#if note && dialog}<p class="amp-error">{note}</p>{/if}
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (dialog = null)}>Cancel</button>
    <button class="amp-btn primary" disabled={busy || !nameField.trim()} onclick={() => (dialog === 'new' ? create() : dialog === 'crate' ? createCrate() : rename())}>{dialog === 'rename' ? 'Rename' : 'Create'}</button>
  {/snippet}
</Dialog>

<SmartEditor open={smartOpen} initial={smartEdit?.value ?? null} editId={smartEdit?.id ?? null} {lists}
  onclose={() => { smartOpen = false; smartEdit = null }} onsaved={smartSaved} />

{#if dialog === 'addlist' && selected && kind === 'crate'}
  {@const id = selected.id}
  {#key id}
    <CrateSources {id} entries={details?.crate?.entries} folders={details?.source_folders ?? []}
      pending={!!details?.generation_pending} {generated} error={note} refresh={async () => { if (selectedId === id) await loadDetails(id) }}
      onfiles={() => { dialog = null; editing = true; adding = true }}
      onclose={() => { dialog = null; editing = true }} />
  {/key}
{/if}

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
  <label class="energy">DJ vibe
    <select class="ob" disabled={busy} value={vibeFor(opts.energy_style).id} onchange={e => {
      const energy_style = vibeFor(e.currentTarget.value).id
      const id = selectedId
      void act(async () => {
        const saved = await call<Options>('playlists', 'set_options', { id, energy_style })
        if (selectedId === id) opts = saved
      })
    }}>
      {#each vibeGroups as group}
        <optgroup label={group.name}>
          {#each group.vibes as vibe}
            <option value={vibe.id}>{vibe.name}</option>
          {/each}
        </optgroup>
      {/each}
    </select>
  </label>
{/snippet}

{#if picking}<SongVersions current={picking.song} close={() => picking = null} choose={chooseVersion} />{/if}
<style>
  button.version { background:none; border:0; color:inherit; text-align:left; cursor:pointer; font:inherit; }
  button.version span {display:block}
  .energy { display: flex; align-items: center; gap: 8px; }
  @media (max-width: 720px) { .energy { flex-basis: 100%; } }
  /* Issue 360 Library mockup, Playlists tab. */
  .meta { font-size: 15px; color: var(--amp-text-2); }
  .ob { height: 36px; padding: 0 12px; border-radius: 8px; border: 1px solid var(--amp-text-2); background: transparent; color: var(--amp-text); font: inherit; font-weight: 600; cursor: pointer; }
  .autosave { margin-left: auto; color: var(--amp-text-soft); font-size: 13px; }
  .screen{width:100%;min-width:0;box-sizing:border-box;padding:12px;display:grid;gap:16px;grid-template-columns:minmax(0,1fr);align-items:start}
  .lists.collapsed{display:none}
  .sugg{min-width:0;padding:12px;border:1px solid var(--amp-line);border-radius:14px}
  @media(pointer:coarse){.detail .drop{display:none}}
  .sugg .t{flex:1;min-width:0;overflow-wrap:anywhere}
  .sugg li{gap:4px!important}.metrics{order:0;white-space:nowrap}
  @container(min-width:850px){.screen.building{grid-template-columns:minmax(0,1fr) 335px}}
  @container(min-width:1200px){.screen.building{grid-template-columns:340px minmax(0,1fr) 335px}.building .lists.collapsed{display:block;margin:0}}
  @media(max-width:720px){.sugg{padding:6px}.sugg .amp-btn{padding:6px}}
  .lists{min-width:0;width:100%;max-width:980px;margin:auto}
  .searchbar{display:flex;align-items:center;gap:10px;justify-content:space-between;overflow-wrap:anywhere}
  .searchbar input{flex:1;min-width:0}
  .back{align-self:flex-start;background:none;color:var(--amp-text);border:0;cursor:pointer;min-height:40px}
  .pickerbox{grid-template-columns:minmax(0,1fr);min-width:0;display:grid;gap:12px;background:var(--amp-panel);padding:12px;border-radius:12px}
  @media(min-width:900px){.screen.split{grid-template-columns:minmax(0,1fr) minmax(0,1fr)}}
  @media(max-width:899px){.split .detail{display:none!important}.screen{padding:4px}.screen .detail{padding:10px}}
  .grip { width: 18px; color: var(--amp-text-dim); cursor: grab; text-align: center; }
  .rows li.over { box-shadow: inset 0 2px 0 var(--amp-accent); }
  .drop { padding: 18px; border: 2px dashed var(--amp-border); border-radius: var(--amp-radius-md); text-align: center; color: var(--amp-text-muted); font-size: 13px; }
  .drop.hot { border-color: var(--amp-accent); color: var(--amp-accent); }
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
  .banner { display: flex; align-items: center; justify-content: space-between; gap: 12px; flex-wrap: wrap; padding: 10px 12px; border-radius: var(--amp-radius); background: var(--amp-raised-low); border: 1px solid var(--amp-accent); }
  .sugg { display: flex; flex-direction: column; gap: 6px; margin-top: 8px; }
  .sugg ul { list-style: none; margin: 0; padding: 0; }
  .sugg li button { flex: none; }
  .sugg li { display: flex; align-items: center; gap: 12px; padding: 8px 6px; border-top: 1px solid var(--amp-line); }
  .smart-how { font-size: 13px; color: var(--amp-text-soft); }
  .meta { color: var(--amp-text-muted); font-size: 13px; }
  .actions { display: flex; gap: 8px; align-items: center; }
  .unlink{color:var(--amp-text-soft);background:none;border:0;font-size:20px;cursor:pointer;min-width:32px;height:40px}
  .rows { list-style: none; margin: 0; padding: 0; }
  .more { display: flex; align-items: center; gap: 12px; padding: 12px 6px; font-size: 13px; color: var(--amp-text-dim); }
  .link { background: none; border: 0; padding: 0; font: inherit; color: var(--amp-accent); text-decoration: underline; cursor: pointer; }
  .rows li { display: flex; align-items: center; gap: clamp(3px,1vw,12px); padding: 8px 6px; border-top: 1px solid var(--amp-line); }
  .rows li.missing .title { color: var(--amp-danger); }
  .n { width: 26px; text-align: right; color: var(--amp-text-dim); font-size: 13px; font-variant-numeric: tabular-nums; }
  .t { flex: 1; min-width: 0; }
  .title { font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .artist { font-size: 13px; color: var(--amp-text-muted); }
  .calm { color: var(--amp-text-muted); padding: 8px 4px; }
  .calm p { margin: 4px 0 0; }
</style>
