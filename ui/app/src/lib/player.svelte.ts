// One shared view of the Player engine for every screen: state, position, queue and
// what's playing (looked up in the Library, or in Podcasts for an episode).
import { learnSkip, moodSkips, useOwnerMood } from './moods'
import { songLabel } from './songs'
import { call, listen, EngineError } from './engine'

type Status = 'playing' | 'paused' | 'stopped'
export type Repeat = 'off' | 'all' | 'one'
interface State { title?: string, artist?: string | null, stream_interrupted?: boolean, state: Status, song: string | null, queue_index: number | null, shuffle?: boolean, repeat?: Repeat, repeat_all_available?: boolean }
interface Position { seconds: number, duration: number }
interface Queue { ids: string[], start: number | null }
export interface NowPlaying { id: string, title: string, artist: string, art: string | null, kind: 'song' | 'episode' | 'book', showId?: string }

class PlayerStore {
  interrupted = $state(false)
  status: Status = $state('stopped')
  song: string | null = $state(null)
  queueIndex: number | null = $state(null)
  seconds = $state(0)
  duration = $state(0)
  queue: string[] = $state([])
  volume = $state(1)
  private details: NowPlaying | null = $state(null)
  get now(): NowPlaying | null {
    const item = this.details
    if (!item || item.kind !== 'song') return item
    const label = songLabel(item.id)
    if (!label || (item.title && item.title !== 'Loading song…' && item.title !== 'Unknown song')) return item
    return { ...item, title: label.title, artist: label.artist ?? item.artist }
  }
  available = $state(true)
  /** Shuffle and repeat live in the player (issue 130); older engines don't send them. */
  shuffle = $state(false)
  repeat: Repeat = $state('off')
  repeatAll = $state(true)
  private started = false
  private titles = new Map<string, NowPlaying>()

  /** Podcasts tells the store about an episode's title before playing it. */
  remember(item: NowPlaying) { this.titles.set(item.id, item) }

  forgetSong(id: string) {
    this.titles.delete(id)
    if (this.song === id) void this.describe(id, false).then(item => {
      if (this.song === id && item.kind === 'song') this.details = item
    })
  }

  start() {
    if (this.started) return
    this.started = true
    listen(['player.state'], a => this.applyState(a.data as State))
    listen(['player.position'], a => {
      const p = a.data as Position
      if (p.duration > 0 && p.seconds >= p.duration - 1.5) this.endedAt = Date.now()
      this.seconds = p.seconds; this.duration = p.duration
    })
    listen(['player.queue'], a => { this.queue = (a.data as Queue).ids })
    void this.refresh()
  }

  private local = false
  private endedAt = 0
  async setShuffle(on: boolean) {
    this.shuffle = on
    try { await call('player', 'set_shuffle', { on }) } catch { this.local = true }
  }
  /** Off → All → One → Off (All is skipped while a smart playlist plays: it never runs out). */
  async cycleRepeat() {
    const order: Repeat[] = this.repeatAll ? ['off', 'all', 'one'] : ['off', 'one']
    const was = this.repeat, next = order[(order.indexOf(this.repeat) + 1) % order.length] ?? 'off'
    this.repeat = next
    void was
    try { await call('player', 'set_repeat', { mode: next }) } catch { this.local = true }
  }
  /** Play a whole list: in order, or shuffled when Shuffle is on (or asked for). */
  async playAll(ids: string[], shuffle = this.shuffle) {
    if (!ids.length) return
    useOwnerMood()
    await this.playSongs(ids, 0, shuffle)
  }

  listSource = $state<{ id: string, kind: import('./dj.svelte').SourceKind, owner?: string, name: string, songs: Set<string> } | null>(null)
  loadingList = $state(false)
  async playList(params: { id: string, shuffle?: boolean, as_profile?: string }, kind: import('./dj.svelte').SourceKind = 'playlist', name = params.id) {
    if (this.loadingList) return
    this.loadingList = true
    try {
      useOwnerMood(params.as_profile)
      const result = await call<{ song_ids: string[] }>('playlists', 'play', {
        ...(kind === 'smart' ? {} : { shuffle: this.shuffle }), ...params, mood_skips: moodSkips(),
      })
      this.listSource = { id: params.id, owner: params.as_profile, kind, name, songs: new Set(result.song_ids) }
      location.hash = '/music'
      void this.refresh()
    } finally { this.loadingList = false }
  }

  async refresh() {
    try {
      const [s, p, q, settings] = await Promise.all([
        call<State>('player', 'state'), call<Position>('player', 'position'),
        call<Queue>('player', 'queue'), call<{ volume: number }>('player', 'settings'),
      ])
      this.applyState(s); this.seconds = p.seconds; this.duration = p.duration
      this.queue = q.ids; this.volume = settings.volume; this.available = true
    } catch { this.available = false }
  }

  private async applyState(s: State) {
    // Repeat done here while the engine can't: the queue ran out (or the song ended) on its own.
    const ended = this.local && this.repeat !== 'off' && Date.now() - this.endedAt < 4000 && this.queueIndex !== null
    const moved = s.queue_index !== this.queueIndex || s.state === 'stopped'
    if (ended && moved) {
      this.endedAt = 0
      const last = this.queueIndex!
      if (this.repeat === 'one') void call('player', 'play', { queue_index: last }).catch(() => {})
      else if (s.state === 'stopped' && last >= this.queue.length - 1) void call('player', 'play', { queue_index: 0 }).catch(() => {})
    }
    this.status = s.state; this.queueIndex = s.queue_index
    if (s.shuffle !== undefined || s.repeat !== undefined) this.local = false
    if (s.shuffle !== undefined) this.shuffle = s.shuffle
    if (s.repeat !== undefined) this.repeat = s.repeat
    this.repeatAll = s.repeat_all_available ?? true
    this.interrupted = s.stream_interrupted === true
    const streamed = s.song?.startsWith('server:') && s.title?.trim() && s.title !== 'Unknown song'
    if (s.song && streamed && s.title) {
      const artist = s.artist?.trim() || songLabel(s.song)?.artist || ''
      if (this.details?.id !== s.song || this.details.title !== s.title || this.details.artist !== artist) {
        this.details = { id: s.song, title: s.title, artist, art: null, kind: 'song' }
        this.remember(this.details)
      }
    }
    if (s.song === this.song) return
    if (s.song && this.listSource && !this.listSource.songs.has(s.song)) this.listSource = null
    this.song = s.song
    if (streamed) return
    if (s.song?.startsWith('file:') && s.title) {
      this.details = { id: s.song, title: s.title, artist: s.artist ?? '', art: null, kind: 'song' }
      return
    }
    this.details = s.song && s.queue_index !== null && !s.song.startsWith('book:')
      ? this.titles.get(s.song) ?? { id: s.song, title: 'Loading song…', artist: '', art: null, kind: 'song' }
      : null
    const pending = this.details
    const item = s.song ? await this.describe(s.song, s.queue_index === null) : null
    if (this.song === s.song && this.details === pending) this.details = item
  }

  private async describe(id: string, maybeEpisode: boolean, retries = 2): Promise<NowPlaying> {
    const known = this.titles.get(id)
    if (known) return known
    if (id.startsWith('book:')) {
      try {
        const { book } = await call<{ book: { title: string, author?: string, cover?: string } }>('bookshelf', 'get', { id: id.slice(5) })
        return { id, kind: 'book', title: book.title, artist: book.author ?? '', art: book.cover ?? null }
      } catch {
        return { id, kind: 'book', title: 'Audiobook', artist: '', art: null }
      }
    }
    try {
      const song = await call<{ title: string, tags: { artist?: string | null } }>('library', 'song', { id })
      const item: NowPlaying = { id, title: song.title, artist: song.tags?.artist ?? 'Unknown artist', art: null, kind: 'song' }
      this.titles.set(id, item)
      void call<string | null>('library', 'artwork', { id, size: 96 }).then(art => {
        if (!art || this.titles.get(id) !== item) return
        const updated = { ...item, art }
        this.titles.set(id, updated)
        if (this.song === id) this.details = updated
      }).catch(() => {})
      return item
    } catch (e) {
      if (id.startsWith('server:') && retries > 0 && e instanceof EngineError && ['timeout', 'busy'].includes(e.code)) {
        await new Promise(resolve => setTimeout(resolve, retries === 2 ? 500 : 2000))
        if (this.song === id) return this.describe(id, maybeEpisode, retries - 1)
      }
      return this.titles.get(id) ?? { id, title: maybeEpisode ? 'Podcast episode' : 'Unknown song', artist: '', art: null, kind: maybeEpisode ? 'episode' : 'song' }
    }
  }

  toggle() { return call('player', this.status === 'playing' ? 'pause' : 'play', {}) }
  async next() {
    const song = this.now?.kind === 'song' ? this.song : null
    const result = await call('player', 'next')
    learnSkip(song)
    return result
  }
  previous() { return call('player', 'previous') }
  seek(seconds: number) { this.seconds = seconds; return call('player', 'seek', { seconds }) }
  setVolume(volume: number) { this.volume = volume; return call('player', 'set_volume', { volume }) }
  buffering = $state(0)
  async playSongs(ids: string[], start = 0, shuffle?: boolean) {
    this.listSource = null
    const remote = ids[start]?.startsWith('server:')
    if (remote) this.buffering++
    try {
      const skipped = shuffle === undefined ? [] : moodSkips()
      await call('player', 'set_queue', shuffle === undefined ? { ids, start } : { ids, start, source: 'all', shuffle, ...(skipped.length ? { mood_skips: skipped } : {}) })
      await call('player', 'play', { queue_index: start })
    } finally { if (remote) this.buffering-- }
  }
}

export const player = new PlayerStore()

export function clock(s: number) {
  if (!Number.isFinite(s) || s < 0) s = 0
  const m = Math.floor(s / 60), r = Math.floor(s % 60)
  return m >= 60 ? `${Math.floor(m / 60)}:${String(m % 60).padStart(2, '0')}:${String(r).padStart(2, '0')}` : `${m}:${String(r).padStart(2, '0')}`
}
