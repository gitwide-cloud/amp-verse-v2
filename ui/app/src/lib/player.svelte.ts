// One shared view of the Player engine for every screen: state, position, queue and
// what's playing (looked up in the Library, or in Podcasts for an episode).
import { call, listen } from './engine'

type Status = 'playing' | 'paused' | 'stopped'
export type Repeat = 'off' | 'all' | 'one'
interface State { state: Status, song: string | null, queue_index: number | null, shuffle?: boolean, repeat?: Repeat, repeat_all_available?: boolean }
interface Position { seconds: number, duration: number }
interface Queue { ids: string[], start: number | null }
export interface NowPlaying { id: string, title: string, artist: string, art: string | null, kind: 'song' | 'episode' }

class PlayerStore {
  status: Status = $state('stopped')
  song: string | null = $state(null)
  queueIndex: number | null = $state(null)
  seconds = $state(0)
  duration = $state(0)
  queue: string[] = $state([])
  volume = $state(1)
  now: NowPlaying | null = $state(null)
  available = $state(true)
  /** Shuffle and repeat live in the player (issue 130); older engines don't send them. */
  shuffle = $state(false)
  repeat: Repeat = $state('off')
  repeatAll = $state(true)
  private started = false
  private titles = new Map<string, NowPlaying>()

  /** Podcasts tells the store about an episode's title before playing it. */
  remember(item: NowPlaying) { this.titles.set(item.id, item) }

  start() {
    if (this.started) return
    this.started = true
    listen(['player.state'], a => this.applyState(a.data as State))
    listen(['player.position'], a => { const p = a.data as Position; this.seconds = p.seconds; this.duration = p.duration })
    listen(['player.queue'], a => { this.queue = (a.data as Queue).ids })
    void this.refresh()
  }

  async setShuffle(on: boolean) {
    const was = this.shuffle; this.shuffle = on
    try { await call('player', 'set_shuffle', { on }) } catch (e) { this.shuffle = was; throw e }
  }
  /** Off → All → One → Off (All is skipped while a smart playlist plays: it never runs out). */
  async cycleRepeat() {
    const order: Repeat[] = this.repeatAll ? ['off', 'all', 'one'] : ['off', 'one']
    const was = this.repeat, next = order[(order.indexOf(this.repeat) + 1) % order.length] ?? 'off'
    this.repeat = next
    try { await call('player', 'set_repeat', { mode: next }) } catch (e) { this.repeat = was; throw e }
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
    this.status = s.state; this.queueIndex = s.queue_index
    if (s.shuffle !== undefined) this.shuffle = s.shuffle
    if (s.repeat !== undefined) this.repeat = s.repeat
    this.repeatAll = s.repeat_all_available ?? true
    if (s.song === this.song) return
    this.song = s.song
    this.now = s.song ? await this.describe(s.song, s.queue_index === null) : null
  }

  private async describe(id: string, maybeEpisode: boolean): Promise<NowPlaying> {
    const known = this.titles.get(id)
    if (known) return known
    try {
      const song = await call<{ title: string, tags: { artist?: string | null } }>('library', 'song', { id })
      let art: string | null = null
      try { art = await call<string>('library', 'artwork', { id, size: 96 }) } catch { /* no artwork */ }
      const item: NowPlaying = { id, title: song.title, artist: song.tags.artist ?? 'Unknown artist', art, kind: 'song' }
      this.titles.set(id, item)
      return item
    } catch {
      return { id, title: maybeEpisode ? 'Podcast episode' : 'Unknown song', artist: '', art: null, kind: maybeEpisode ? 'episode' : 'song' }
    }
  }

  toggle() { return call('player', this.status === 'playing' ? 'pause' : 'play', {}) }
  next() { return call('player', 'next') }
  previous() { return call('player', 'previous') }
  seek(seconds: number) { this.seconds = seconds; return call('player', 'seek', { seconds }) }
  setVolume(volume: number) { this.volume = volume; return call('player', 'set_volume', { volume }) }
  playSongs(ids: string[], start = 0) {
    return call('player', 'set_queue', { ids, start }).then(() => call('player', 'play', { queue_index: start }))
  }
}

export const player = new PlayerStore()

export function clock(s: number) {
  if (!Number.isFinite(s) || s < 0) s = 0
  const m = Math.floor(s / 60), r = Math.floor(s % 60)
  return m >= 60 ? `${Math.floor(m / 60)}:${String(m % 60).padStart(2, '0')}:${String(r).padStart(2, '0')}` : `${m}:${String(r).padStart(2, '0')}`
}
