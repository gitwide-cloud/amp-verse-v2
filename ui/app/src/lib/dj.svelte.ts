// DJ screen state: the two decks from the DJ engine (dj.decks, every 100 ms while live),
// DJ⚡Ai's plan and requests (dj.ai.plan, dj.ai.requests), and song details for what's on the decks.
// Faders send at most every 40 ms; while a control is being moved, its value isn't overwritten by
// announcements for half a second, so it doesn't jump back under the finger.
import type { Deck, DeckState, State } from '@amp/api/dj'
import type { Plan, SongRequest } from '@amp/api/dj-ai'
import type { Song } from '@amp/api/library'
import { call, listen, EngineError } from './engine'

export interface SongInfo { id: string, title: string, artist: string, bpm: number | null, key: string | null, cueIn: number, cues: { number: number, label: string, kind: string, seconds: number }[] }
export type Status = 'loading' | 'ready' | 'missing' | 'error'

const HOLD_MS = 500
const SEND_MS = 40

function songInfo(s: Song): SongInfo {
  return {
    id: s.id, title: s.tags.title || s.title, artist: s.tags.artist ?? '', bpm: s.preparation.bpm, key: s.preparation.key,
    cueIn: s.preparation.cue_in,
    cues: s.cues.filter(c => c.number != null && c.number > 0 && c.number < 8)
      .map(c => ({ number: c.number as number, label: c.label, kind: c.kind, seconds: c.seconds }))
      .sort((x, y) => x.number - y.number),
  }
}

class DjStore {
  state: State | null = $state(null)
  plan: Plan | null = $state(null)
  requests: SongRequest[] = $state([])
  songs: Record<string, SongInfo> = $state({})
  status: Status = $state('loading')
  problem = $state('')
  /** The last thing that went wrong, shown under the decks. Cleared after a few seconds. */
  note = $state('')
  aiInstalled = $state(true)
  /** Filter sweep per deck (-1 low-pass … 0 off … 1 high-pass); the engine reports only Hz. */
  sweep: Record<Deck, number> = $state({ a: 0, b: 0 })

  private held = new Map<string, { value: number, until: number }>()
  private timers = new Map<string, ReturnType<typeof setTimeout>>()
  private queued = new Map<string, () => Promise<unknown>>()
  private noteTimer: ReturnType<typeof setTimeout> | undefined
  private stops: (() => void)[] = []
  private users = 0

  /** Call from the DJ screen's onMount; returns the cleanup. */
  start(): () => void {
    if (this.users++ === 0) {
      this.load()
      this.stops.push(listen(['dj.decks'], a => this.apply(a.data as State)))
      this.stops.push(listen(['dj.ai.plan'], a => { this.plan = a.data as Plan; this.fetchSongs() }))
      this.stops.push(listen(['dj.ai.requests'], () => this.loadRequests()))
    }
    return () => {
      if (--this.users > 0) return
      this.stops.forEach(s => s()); this.stops = []
    }
  }

  async load() {
    try {
      this.apply(await call<State>('dj', 'state'))
      this.status = 'ready'
    } catch (e) {
      if (e instanceof EngineError && e.missing) this.status = 'missing'
      else { this.status = 'error'; this.problem = (e as Error).message }
      return
    }
    try {
      this.plan = await call<Plan>('dj.ai', 'plan')
      await this.loadRequests()
      this.fetchSongs()
    } catch (e) {
      if (e instanceof EngineError && e.missing) this.aiInstalled = false
    }
  }

  private async loadRequests() {
    try { this.requests = await call<SongRequest[]>('dj.ai', 'requests') } catch { /* shown as empty */ }
    this.fetchSongs()
  }

  private apply(next: State) {
    const now = performance.now()
    for (const [key, h] of this.held) {
      if (h.until < now) { this.held.delete(key); continue }
      write(next, key, h.value)
    }
    this.state = next
    this.fetchSongs()
  }

  private wanted(): string[] {
    const ids = new Set<string>()
    for (const d of ['a', 'b'] as const) { const s = this.state?.[d].song; if (s) ids.add(s) }
    if (this.plan?.current) ids.add(this.plan.current)
    for (const t of this.plan?.next ?? []) ids.add(t.song)
    for (const r of this.requests) ids.add(r.song)
    return [...ids]
  }
  private fetching = new Set<string>()
  private fetchSongs() {
    for (const id of this.wanted()) {
      if (this.songs[id] || this.fetching.has(id)) continue
      this.fetching.add(id)
      call<Song>('library', 'song', { id })
        .then(s => { this.songs[id] = songInfo(s) })
        .catch(() => { this.songs[id] = { id, title: 'Unknown song', artist: '', bpm: null, key: null, cueIn: 0, cues: [] } })
        .finally(() => this.fetching.delete(id))
    }
  }

  say(message: string) {
    this.note = message
    clearTimeout(this.noteTimer)
    this.noteTimer = setTimeout(() => (this.note = ''), 6000)
  }

  /** Run one engine call and show its error, if any, in plain words. */
  async act(engine: string, method: string, params: unknown = {}, fail = ''): Promise<boolean> {
    try { await call(engine, method, params); return true } catch (e) {
      this.say(fail || explain(method, (e as Error).message))
      return false
    }
  }

  /** Set a continuous control now on screen, and send it at most every 40 ms. */
  slide(key: string, value: number, send: () => Promise<unknown>) {
    if (this.state) write(this.state, key, value)
    this.held.set(key, { value, until: performance.now() + HOLD_MS })
    this.queued.set(key, send)
    if (this.timers.has(key)) return
    const flush = () => {
      const job = this.queued.get(key)
      this.queued.delete(key)
      if (!job) { this.timers.delete(key); return }
      job().catch(e => this.say(explain(key, (e as Error).message)))
      this.timers.set(key, setTimeout(flush, SEND_MS))
    }
    flush()
  }

  deck(d: Deck): DeckState | null { return this.state?.[d] ?? null }

  // Decks
  load_(deck: Deck, song: string) { return this.act('dj', 'load', { deck, song }) }
  playPause(deck: Deck) { const s = this.deck(deck); return this.act('dj', s?.playing ? 'pause' : 'play', { deck }) }
  cue(deck: Deck, index: number) { return this.act('dj', 'cue', { deck, index }) }
  sync(deck: Deck) { return this.act('dj', 'sync', { deck }, 'Sync needs a song with a BPM on both decks.') }
  brake(deck: Deck) { return this.act('dj', 'brake', { deck, duration_ms: 1500 }) }
  keyLock(deck: Deck, on: boolean) { return this.act('dj', 'set_key_lock', { deck, on }) }
  tempo(deck: Deck, rate: number) { this.slide(`${deck}.rate`, rate, () => call('dj', 'set_tempo', { deck, rate })) }
  fader(deck: Deck, value: number) { this.slide(`${deck}.fader`, value, () => call('dj', 'set_fader', { deck, value })) }
  eq(deck: Deck, band: 0 | 1 | 2, value: number) {
    this.slide(`${deck}.eq.${band}`, value, () => {
      const eq = this.deck(deck)?.eq ?? [0, 0, 0]
      return call('dj', 'set_eq', { deck, low: eq[0], mid: eq[1], high: eq[2] })
    })
  }
  filter(deck: Deck, filter: number) {
    this.sweep[deck] = filter
    this.slide(`${deck}.sweep`, filter, () => call('dj', 'set_filter', { deck, filter }))
  }
  echo(deck: Deck, on: boolean) {
    const s = this.deck(deck)
    const beat = s?.bpm ? 60000 / (s.bpm * s.rate) : 500
    const delay_ms = Math.round(Math.min(2000, Math.max(1, beat * 0.75)))
    return this.act('dj', 'set_echo', { deck, delay_ms, feedback: on ? 0.45 : 0, mix: on ? 0.35 : 0 })
  }
  crossfader(value: number) { this.slide('cross', value, () => call('dj', 'set_crossfader', { value })) }
  handBack() { return this.act('dj', 'set_auto', { on: true }) }

  // DJ⚡Ai
  async startAi(playlist_id: string, energy_style: string) {
    if (await this.act('dj.ai', 'start', { playlist_id, energy_style })) this.plan = await call<Plan>('dj.ai', 'plan').catch(() => this.plan)
  }
  stopAi() { return this.act('dj.ai', 'stop') }
  skip() { return this.act('dj.ai', 'skip', {}, 'Couldn\'t skip: DJ⚡Ai has nothing ready to mix in yet.') }
  request(method: 'play_next' | 'mix_now' | 'remove_request', request: string) {
    return this.act('dj.ai', method, { request }).then(ok => { if (ok) this.loadRequests(); return ok })
  }
  block(guest: string) { return this.act('dj.ai', 'block', { guest }).then(ok => { if (ok) this.loadRequests(); return ok }) }
}

/** Put one held value back into a state from the engine. Keys: cross, a.fader, a.rate, a.eq.0, a.sweep. */
function write(s: State, key: string, value: number) {
  if (key === 'cross') { s.crossfader = value; return }
  const [deck, field, band] = key.split('.') as [Deck, string, string?]
  const d = s[deck]
  if (!d) return
  if (field === 'fader') d.fader = value
  else if (field === 'rate') d.rate = value
  else if (field === 'eq' && band) d.eq[Number(band) as 0 | 1 | 2] = value
}

function explain(what: string, message: string) {
  if (/device|output|audio/i.test(message)) return 'The DJ has no sound output. Pick one under Output at the top of this screen.'
  if (what === 'load') return 'Couldn\'t load that song. It may have moved or be in a format the DJ can\'t read.'
  return message || 'That didn\'t work.'
}

export const dj = new DjStore()

export function time(seconds: number) {
  const s = Math.max(0, Math.round(seconds))
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`
}
