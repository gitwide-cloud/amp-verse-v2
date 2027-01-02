// DJ screen state: the two decks from the DJ engine (dj.decks, every 100 ms while live),
// DJ⚡Ai's plan and requests (dj.ai.plan, dj.ai.requests), and song details for what's on the decks.
// Faders send at most every 40 ms; while a control is being moved, its value isn't overwritten by
// announcements for half a second, so it doesn't jump back under the finger.
import type { Deck, DeckState, SideState, State } from '@amp/api/dj'
import { onConnection } from '@amp/api'
import { mixLevel, referenceDeck } from './djTransport'
import type { Plan, SongRequest } from '@amp/api/dj-ai'
import type { Song } from '@amp/api/library'
import { call, listen, EngineError } from './engine'
import { moodSkips, learnSkip, useOwnerMood } from './moods'

export type View = 'simple' | 'pro'
import { vibeFor, type Style } from './vibes'
export type { Style } from './vibes'
export type SourceKind = 'playlist' | 'smart' | 'crate'
export interface Prefs { view: View, six: boolean, style: Style, playlist: string, sourceType?: SourceKind }
const PREFS = 'amp.dj.prefs'
const PADS = 'amp.dj.samplerPads'
const VOLUME = 'amp.dj.samplerVolume'
function readVolume(): number { try { const v = Number(localStorage.getItem(VOLUME)); return Number.isFinite(v) && localStorage.getItem(VOLUME) !== null ? Math.min(1, Math.max(0, v)) : 1 } catch { return 1 } }
function readPrefs(): Prefs {
  const base: Prefs = { view: 'simple', six: true, style: vibeFor().id, playlist: '' }
  try {
    const saved = JSON.parse(localStorage.getItem(PREFS) ?? '{}')
    return { ...base, ...saved, style: vibeFor(saved?.style).id }
  } catch { return base }
}
export type Fx = 'echo' | 'filter' | 'robot' | 'auto_tune' | 'reverb' | 'flanger' | 'lofi' | 'brake'
/** Effect pads: which engine method each uses (advanced ones need Lab). */
export const FX: { id: Fx, label: string, method: string }[] = [
  { id: 'echo', label: 'Echo', method: 'set_echo' }, { id: 'filter', label: 'Filter', method: 'set_filter' },
  { id: 'robot', label: 'Robot', method: 'set_robot' }, { id: 'auto_tune', label: 'Auto-Tune', method: 'set_auto_tune' },
  { id: 'reverb', label: 'Reverb', method: 'set_reverb' }, { id: 'flanger', label: 'Flanger', method: 'set_flanger' },
  { id: 'lofi', label: 'Lo-fi', method: 'set_lofi' }, { id: 'brake', label: 'Brake', method: 'brake' },
]

export interface SongInfo { id: string, title: string, artist: string, bpm: number | null, key: string | null, cueIn: number, sections?: Song['cues'], cues: { number: number, label: string, kind: string, seconds: number }[] }
export type Status = 'loading' | 'ready' | 'missing' | 'error'

const HOLD_MS = 500
const SEND_MS = 40

function songInfo(s: Song): SongInfo {
  const pads = [...s.cues]
  let cueIn = s.preparation.cue_in
  for (const [number, seconds, kind, label] of s.dj_pads ?? []) {
    if (!number) cueIn = seconds
    else if (!pads.some(c => c.number === number)) pads.push({ id: 'pad-' + number, number, seconds, kind, label })
  }
  return {
    id: s.id, title: s.tags.title || s.title, artist: s.tags.artist ?? '', bpm: s.preparation.bpm, key: s.preparation.key,
    cueIn, sections: pads,
    cues: pads.filter(c => c.number != null && c.number > 0 && c.number < 8)
      .map(c => ({ number: c.number as number, label: c.label, kind: c.kind, seconds: c.seconds }))
      .sort((x, y) => x.number - y.number),
  }
}

class DjStore {
  state: State | null = $state(null)
  // Keep the last engine snapshot separate from pending slider positions.
  private measured = $state.raw({ reference: referenceDeck(null), a: 0, b: 0 })
  plan: Plan | null = $state(null)
  requests: SongRequest[] = $state([])
  songs: Record<string, SongInfo> = $state({})
  status: Status = $state('loading')
  problem = $state('')
  /** Where the mix plays, and where you listen ahead (headphones / preview). Remembered on this device. */
  mainOut = $state(readOut('main'))
  phonesOut = $state(readOut('phones'))
  async setMain(id: string) {
    this.mainOut = id; saveOut('main', id)
    return this.act('dj', 'set_output', { device_id: id }, `Couldn't play the mix on “${outName(id)}”.`)
  }
  async setPhones(id: string) {
    this.phonesOut = id; saveOut('phones', id)
    return this.act('dj', 'set_preview_output', { device_id: id }, `Couldn't send the headphones to “${outName(id)}”.`)
  }
  /** Put the remembered outputs back when the DJ screen opens. */
  restoreOutputs() {
    if (this.mainOut !== 'default') void call('dj', 'set_output', { device_id: this.mainOut }).catch(() => {})
    if (this.phonesOut !== 'default') void call('dj', 'set_preview_output', { device_id: this.phonesOut }).catch(() => {})
  }
  /** The last thing that went wrong, shown under the decks. Cleared after a few seconds. */
  note = $state('')
  aiInstalled = $state(true)
  prefs: Prefs = $state(readPrefs())
  /** Effects this install can run (basic ones always; the rest come with Lab). */
  filters: string[] = $state(['set_eq', 'set_filter', 'set_echo', 'brake'])
  /** Sampler pads (shared by both decks): the song each holds, kept in this browser. */
  pads: ({ song: string, name: string } | null)[] = $state(readPads())
  /** A manual "Mix now" in progress (crossfader moving), so the button shows it. */
  mixing = $state(false)
  /** Filter sweep per deck (-1 low-pass … 0 off … 1 high-pass); the engine reports only Hz. */
  sweep: Record<Deck, number> = $state({ a: 0, b: 0 })

  private held = new Map<string, { value: number, until: number }>()
  private timers = new Map<string, ReturnType<typeof setTimeout>>()
  private queued = new Map<string, () => Promise<unknown>>()
  private noteTimer: ReturnType<typeof setTimeout> | undefined
  private stops: (() => void)[] = []
  private users = 0
  private session = 0
  private aiSession = 0
  private serviceLost = false

  // Android can replace the DJ service without disconnecting the host WebView.
  // Its fresh, idle mixer won't publish a deck tick until playback starts.
  private engineChanged({ id, state }: { id: string, state: string }) {
    if (id !== 'dj' && id !== 'dj.ai') return
    if (state === 'running') {
      if (id === 'dj') {
        if (this.serviceLost) this.session++
        void this.load()
      } else if (!this.serviceLost) {
        this.aiSession++
        void this.loadPlan()
      }
      return
    }
    this.aiSession++
    this.aiInstalled = false
    this.plan = null
    this.requests = []
    if (id !== 'dj') return
    this.session++
    this.serviceLost = true
    this.stopManualMix()
    this.held.clear()
    this.queued.clear()
    this.timers.forEach(timer => clearTimeout(timer))
    this.timers.clear()
    this.listening = null
    this.state = null
    this.measured = { reference: undefined, a: 0, b: 0 }
    this.status = 'error'
    this.problem = 'The DJ service stopped. Waiting for it to reconnect.'
  }

  /** Call from the DJ screen's onMount; returns the cleanup. */
  start(): () => void {
    if (this.users++ === 0) {
      let disconnected = false
      this.stops.push(onConnection(up => {
        if (up && disconnected) void this.load()
        disconnected = !up
      }))
      if (this.sampleVolume !== 1) void call("dj", "sample_volume", { value: this.sampleVolume }).catch(() => {})
      this.stops.push(listen(['core.engines'], a => this.engineChanged(a.data as { id: string, state: string })))
      this.stops.push(listen(['dj.decks'], a => { if (!this.serviceLost) this.apply(a.data as State) }))
      this.stops.push(listen(['dj.ai.plan'], a => {
        if (this.serviceLost || !this.aiInstalled) return
        this.plan = a.data as Plan
        this.fetchSongs()
      }))
      this.stops.push(listen(['dj.ai.requests'], () => { if (this.aiInstalled) void this.loadRequests() }))
      void this.load()
    }
    return () => {
      if (--this.users > 0) return
      this.stops.forEach(s => s()); this.stops = []
    }
  }

  async load() {
    const session = this.session
    try {
      const previous = this.state
      const snapshot = await call<State>('dj', 'state')
      if (session !== this.session) return
      this.serviceLost = false
      if (this.state === previous) this.apply(snapshot)
      this.status = 'ready'
    } catch (e) {
      if (session !== this.session || this.serviceLost) return
      if (e instanceof EngineError && e.missing) this.status = 'missing'
      else { this.status = 'error'; this.problem = (e as Error).message }
      return
    }
    call<string[]>('dj', 'filters').then(f => { if (session === this.session) this.filters = f }).catch(() => {})
    await this.loadPlan()
  }

  private async loadPlan() {
    const session = this.aiSession
    try {
      const previous = this.plan
      const plan = await call<Plan>('dj.ai', 'plan')
      if (session !== this.aiSession) return
      this.aiInstalled = true
      if (this.plan === previous) this.plan = plan
      await this.loadRequests()
      this.fetchSongs()
    } catch (e) {
      if (session === this.aiSession && e instanceof EngineError && e.missing) this.aiInstalled = false
    }
  }

  private async loadRequests() {
    const session = this.aiSession
    try {
      const requests = await call<SongRequest[]>('dj.ai', 'requests')
      if (session !== this.aiSession) return
      this.requests = requests
    } catch { /* shown as empty */ }
    this.fetchSongs()
  }

  private apply(next: State) {
    const now = performance.now()
    this.measured = { reference: referenceDeck(next), a: mixLevel(next, 'a'), b: mixLevel(next, 'b') }
    if (next.transitioning) this.held.delete('cross')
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
    for (const x of this.state?.side ?? []) if (x.deck.song) ids.add(x.deck.song)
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
  get reference() { return this.measured.reference }
  mixLevel(deck: Deck) { return this.measured[deck] }

  deckLabel(deck: Deck, detail = false) {
    const s = this.deck(deck)
    if (!s?.song) return 'EMPTY'
    const info = this.songs[s.song]
    if (!s.playing) {
      if (s.duration > 0 && s.seconds >= s.duration) return 'ENDED'
      const incoming = this.auto && this.plan?.next[0]
      if (incoming && incoming.deck === deck && incoming.song === s.song) return 'CUED'
      return s.seconds > 0 ? 'PAUSED' : 'READY'
    }
    if (s.buffering) return 'BUFFERING'
    const text = section(info, s.seconds, s.bpm ? s.bpm * s.rate : null) || 'PLAYING'
    return detail ? text : text.split(' · ')[0]
  }

  // Decks
  load_(deck: Deck, song: string) { return this.act('dj', 'load', { deck, song }) }
  // Pro decks 3–6 (issue 360): played by hand next to DJ⚡Ai; Move hands one to deck A or B.
  side(slot: number): SideState | null { return this.state?.side?.find(x => x.slot === slot) ?? null }
  loadSide(slot: number, song: string) { return this.act('dj', 'side_load', { slot, song }, 'Couldn\'t load that on deck ' + slot + '.') }
  sidePlayPause(slot: number) { return this.act('dj', this.side(slot)?.deck.playing ? 'side_pause' : 'side_play', { slot }) }
  sideCue(slot: number) { return this.act('dj', 'side_cue', { slot, index: 0 }) }
  sideFader(slot: number, value: number) { return this.act('dj', 'side_fader', { slot, value }) }
  sideSync(slot: number) { return this.act('dj', 'side_sync', { slot }, 'Sync needs a song with a BPM here and on the playing deck.') }
  sideLoop(slot: number, beats: number) { return this.act('dj', 'side_loop', { slot, beats }, 'That loop doesn\'t fit before the end of the song.') }
  sideMove(slot: number, to: Deck) { return this.act('dj', 'side_move', { slot, to }, `Deck ${to.toUpperCase()} is playing. Move it when that deck stops.`) }
  playPause(deck: Deck) { const s = this.deck(deck); return this.act('dj', s?.playing ? 'pause' : 'play', { deck }) }
  cue(deck: Deck, index: number) {
    const song = this.deck(deck)?.song
    const seconds = song && index ? this.songs[song]?.cues.find(c => c.number === index)?.seconds : undefined
    return this.act('dj', 'cue', { deck, index, song, seconds })
  }
  async addCue(id: string, number: number, seconds: number, label: string) {
    await call('library', 'add_cue', { id, cues: { id: 'pad-' + number + '-' + Date.now(), number, seconds, label, kind: 'hot_cue' } })
    this.songs[id] = songInfo(await call<Song>('library', 'song', { id }))
  }
  // Issue 360: loops and beat jumps on decks A and B, and the overview waveforms.
  listening: Deck | null = $state(null)
  async listen(deck: Deck | null) {
    const next = this.listening === deck ? null : deck
    if (await this.act('dj', 'listen', { deck: next }, 'Couldn\'t send that deck to the headphones.')) this.listening = next
  }
  loopOf(deck: Deck) { return this.state?.loops?.[deck === 'a' ? 0 : 1] ?? 0 }
  loop(deck: Deck, beats: number) { return this.act('dj', 'loop', { deck, beats }, 'That loop doesn\'t fit before the end of the song, or the song has no BPM yet.') }
  jump(deck: Deck, beats: number) { return this.act('dj', 'jump', { deck, beats }, 'Beat jumps need a song with a BPM.') }
  energy: Record<string, number[]> = $state({})
  waves: Record<string, number[]> = $state({})
  private waveAsked = new Set<string>()
  waveFor(deck: Deck | '3' | '4' | '5' | '6', song: string | null | undefined) {
    if (!song) return null
    // Read inside $derived: fetch outside it (a derived can't change state).
    if (!this.waves[song] && !this.waveAsked.has(song)) {
      this.waveAsked.add(song)
      queueMicrotask(() => {
        call<number[] | { peaks: number[], energy: number[] }>('dj', 'waveform', { deck, buckets: 200, with_energy: true }).then(w => {
          const peaks = Array.isArray(w) ? w : w.peaks
          this.energy[song] = Array.isArray(w) ? peaks : w.energy
          this.waves[song] = peaks
        }).catch(() => { this.waveAsked.delete(song) })
      })
    }
    return this.waves[song]?.length ? this.waves[song] : null
  }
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
  backup = $state<{ owner: string, name: string } | null>(null)
  manualSource = $state<import('./djSources').DjSource | null>(null)
  async openManual(list: { id: string, smart: boolean, kind?: SourceKind, owner?: string, name?: string }) {
    if (this.warming || this.starting) return
    this.warming = true
    try {
      if (this.plan?.running && !(await this.stopAi())) throw new Error('Could not stop DJ AI.')
      this.selectSource(list)
      this.manualSource = { ...list, name: list.name ?? 'Station', kind: this.prefs.sourceType }
      location.hash = '/dj'
    } catch (e) { this.warming = false; throw e }
  }
  selectSource(list: { id: string, smart: boolean, kind?: SourceKind, owner?: string, name?: string }) {
    this.backup = list.owner ? { owner: list.owner, name: list.name ?? list.id } : null
    this.setPrefs({ playlist: list.id, sourceType: list.smart ? 'smart' : list.kind ?? 'playlist' })
  }
  setPrefs(patch: Partial<Prefs>) {
    this.prefs = { ...this.prefs, ...patch }
    try { localStorage.setItem(PREFS, JSON.stringify(this.backup ? { ...this.prefs, playlist: '', sourceType: undefined } : this.prefs)) } catch { /* private mode */ }
  }
  /** DJ⚡Ai mixes when it's running and nobody has touched a control since. */
  get auto() { return !!this.plan?.running && !this.state?.manual }
  /** Hand back: DJ⚡Ai starts again from the chosen playlist (the engine has no resume yet). */
  async handBack() {
    if (!this.prefs.playlist) { this.say('Pick a playlist under Vibe first.'); return false }
    return this.startAi(this.prefs.playlist, this.prefs.style)
  }
  /** "I mix": DJ⚡Ai stops; the decks keep playing. */
  async takeOver() { if (this.plan?.running) await this.stopAi() }

  /** Effects: on/off per deck with settings that sound right without tweaking. */
  fxOn(deck: Deck, fx: Fx): boolean {
    const s = this.deck(deck); if (!s) return false
    switch (fx) {
      case 'echo': return s.echo_mix > 0
      case 'filter': return Math.abs(this.sweep[deck]) > 0.02
      case 'robot': return s.robot_mix > 0
      case 'auto_tune': return s.auto_tune_strength > 0
      case 'reverb': return s.reverb_mix > 0
      case 'flanger': return s.flanger_mix > 0
      case 'lofi': return s.lofi_mix > 0
      case 'brake': return s.brake_remaining_ms > 0
    }
  }
  fxAvailable(fx: Fx) { const m = FX.find(f => f.id === fx)!.method; return this.filters.includes(m) }
  async fx(deck: Deck, fx: Fx) {
    if (!this.fxAvailable(fx)) { this.say(`${FX.find(f => f.id === fx)!.label} comes with the Lab add-on.`); return }
    const on = !this.fxOn(deck, fx)
    switch (fx) {
      case 'echo': return this.echo(deck, on)
      case 'filter': return this.filter(deck, on ? -0.45 : 0)
      case 'robot': return this.act('dj', 'set_robot', { deck, hz: 120, mix: on ? 0.6 : 0 })
      case 'auto_tune': return this.act('dj', 'set_auto_tune', { deck, strength: on ? 0.8 : 0 })
      case 'reverb': return this.act('dj', 'set_reverb', { deck, decay_ms: 1800, mix: on ? 0.35 : 0 })
      case 'flanger': return this.act('dj', 'set_flanger', { deck, rate_hz: 0.25, depth_ms: 4, mix: on ? 0.5 : 0 })
      case 'lofi': return this.act('dj', 'set_lofi', { deck, bits: 8, hold_frames: 4, mix: on ? 0.7 : 0 })
      case 'brake': return this.brake(deck)
    }
  }

  // Sampler: 3 banks of 8 pads, shared by both decks; sounds up to 30 s. The engine holds 8 sounds,
  // one per slot, so a pad in another bank is loaded into its slot when it's hit.
  bank = $state(0)
  readonly BANKS = 3
  private slots: (number | null)[] = Array(8).fill(null)
  sampleVolume = $state(readVolume())
  async loadPad(pad: number, song: string, name: string) {
    if (!(await this.act('dj', 'sample_load', { pad: pad % 8, song }, 'That sound is longer than 30 seconds, or couldn\'t be read.'))) return false
    this.slots[pad % 8] = pad
    while (this.pads.length <= pad) this.pads.push(null)
    this.pads[pad] = { song, name }
    try { localStorage.setItem(PADS, JSON.stringify(this.pads)) } catch { /* private mode */ }
    return true
  }
  async hitPad(pad: number) {
    const p = this.pads[pad]; if (!p) return
    const slot = pad % 8
    // Another bank's sound, or the engine forgot it after a restart: load it again, then play.
    if (this.slots[slot] !== pad || !(await call('dj', 'sample_trigger', { pad: slot }).then(() => true, () => false))) {
      if (await this.loadPad(pad, p.song, p.name)) await this.act('dj', 'sample_trigger', { pad: slot })
    }
  }
  async setSampleVolume(value: number) {
    this.sampleVolume = Math.min(1, Math.max(0, value))
    try { localStorage.setItem(VOLUME, String(this.sampleVolume)) } catch { /* private mode */ }
    await call('dj', 'sample_volume', { value: this.sampleVolume }).catch(() => { /* older DJ engine: no sampler level */ })
  }

  /** "Mix now" while you mix: start the other deck and move the crossfader over 8 seconds. */
  async manualMix() {
    const s = this.state; if (!s || this.mixing) return
    const session = this.session
    const from = this.reference ?? (s.crossfader <= 0 ? 'a' : 'b')
    const to: Deck = from === 'a' ? 'b' : 'a'
    if (!s[to].song) { this.say(`Load a song on deck ${to.toUpperCase()} first.`); return }
    if (!s[to].playing && !(await this.act('dj', 'play', { deck: to }))) return
    if (session !== this.session) return
    this.mixing = true
    const start = s.crossfader, end = to === 'b' ? 1 : -1, ms = 8000, t0 = performance.now()
    await new Promise<void>(done => {
      const step = () => {
        if (session !== this.session || !this.mixing) return done()
        const k = Math.min(1, (performance.now() - t0) / ms)
        const eased = k < 0.5 ? 4 * k * k * k : 1 - Math.pow(-2 * k + 2, 3) / 2
        this.crossfader(start + (end - start) * eased)
        if (k < 1 && this.mixing) requestAnimationFrame(step); else done()
      }
      requestAnimationFrame(step)
    })
    if (session !== this.session) return
    if (this.mixing) await this.act('dj', 'pause', { deck: from })
    this.mixing = false
  }
  stopManualMix() { this.mixing = false }

  // DJ⚡Ai
  warming = $state(false)
  retryWarmup = $state<(() => void) | null>(null)
  async openAi(playlist: string, sourceType: SourceKind, style: Style, backup: { owner: string, name: string } | null = null) {
    if (this.warming || this.starting) return
    this.warming = true
    try {
      this.retryWarmup = null
      await this.beginMix(playlist, style, sourceType, backup?.owner)
      this.manualSource = null
      this.backup = backup
      this.setPrefs({ playlist, sourceType, style })
      location.hash = '/dj'
    } catch (e) {
      if (!(e instanceof EngineError && e.code === 'timeout')) throw e
      this.retryWarmup = () => {
        void this.openAi(playlist, sourceType, style, backup).catch(error => this.say(error.message))
      }
    } finally { this.warming = false }
  }
  private async beginMix(playlist_id: string, style: string, source_type?: SourceKind, as_profile?: string) {
    useOwnerMood(as_profile)
    const session = this.aiSession
    const plan = await call<Plan>('dj.ai', 'start', { playlist_id, source_type, energy_style: vibeFor(style).id, as_profile, mood_skips: moodSkips() })
    const started = typeof plan?.running === 'boolean' ? plan : await call<Plan>('dj.ai', 'plan')
    if (session !== this.aiSession) throw new Error('The DJ service stopped. Try starting the mix again.')
    this.plan = started
    if (!this.plan.running || this.plan.manual) throw new Error('DJ AI didn’t start. Check that the playlist contains playable songs.')
    if (this.state?.manual) this.state = { ...this.state, manual: false }
    this.fetchSongs()
  }

  starting = $state(false)
  async startAi(playlist_id: string, energy_style: string) {
    if (this.starting || this.warming) return false
    this.starting = true
    this.note = ''
    try {
      const selected = this.prefs.playlist === playlist_id
      await this.beginMix(playlist_id, energy_style, selected ? this.prefs.sourceType : undefined, selected ? this.backup?.owner : undefined)
      return true
    } catch (e) {
      this.say(explain('start', (e as Error).message))
      return false
    } finally { this.starting = false }
  }
  stopAi() { return this.act('dj.ai', 'stop') }
  skip() { return this.skipSong(this.plan?.current) }

  async dislike(deck: Deck) {
    const song = this.deck(deck)?.song
    if (!song) return
    if (!this.auto) {
      if (await this.act('dj', 'pause', { deck, song, dismiss: true })) this.say('Removed from this deck only.')
      return
    }
    const incoming = this.plan?.next[0]
    if (incoming?.deck === deck && incoming.song === song) return this.skipSong(song, 0, true)
    if (this.plan?.current === song) return this.skipSong(song, undefined, true)
    this.say('The deck changed. Check the song and try again.')
  }

  private async skipSong(song?: string | null, index?: number, dislike = false) {
    if (!song) { this.say('No song is ready to skip.'); return false }
    try {
      const result = await call<{ editable_source?: string } | null>('dj.ai', index == null ? 'skip' : 'skip_next',
        { song, index, dislike })
      if (!dislike) learnSkip(song)
      else if (result?.editable_source) {
        if (await this.act('playlists', 'dislike', { id: result.editable_source, song }, 'Skipped, but the change to your list could not be saved.')) {
          this.say('Removed from this list. The audio file is unchanged.')
        }
      } else this.say('Skipped for this session only.')
      return true
    } catch (error) {
      this.say(explain('skip', (error as Error).message))
      return false
    }
  }
  // Issue 360 Hold and Skip: stay on this song, or drop the song lined up next.
  hold(on: boolean) { return this.act('dj.ai', 'hold', { on }) }
  skipNext(index = 0, song = this.plan?.next[index]?.song) { return this.skipSong(song, index) }
  request(method: 'play_next' | 'mix_now' | 'remove_request', request: string) {
    return this.act('dj.ai', method, { request }).then(ok => { if (ok) this.loadRequests(); return ok })
  }
  block(guest: string) { return this.act('dj.ai', 'block', { guest }).then(ok => { if (ok) this.loadRequests(); return ok }) }
}

/** Put one held value back into a state from the engine. Keys: cross, a.fader, a.rate, a.eq.0, a.sweep. */
function readPads(): ({ song: string, name: string } | null)[] {
  try { const v = JSON.parse(localStorage.getItem(PADS) ?? "[]"); return Array.from({ length: 24 }, (_, i) => v[i] ?? null) } catch { return Array(24).fill(null) }
}

/** Where a deck is in its song, from its cues: the section it's in and how long until the next. */
export function section(info: SongInfo | undefined, seconds: number, bpm: number | null) {
  if (!info) return ''
  const cues = [{ label: 'Intro', seconds: info.cueIn }, ...info.cues].sort((x, y) => x.seconds - y.seconds)
  const now = [...cues].reverse().find(c => c.seconds <= seconds + 0.05)
  const next = cues.find(c => c.seconds > seconds + 0.05)
  const name = (now?.label || 'Playing').toUpperCase()
  if (!next) return name
  const left = next.seconds - seconds
  return bpm ? `${name} · ${Math.max(1, Math.round((left * bpm) / 240))} bars left` : `${name} · ${time(left)} left`
}

function write(s: State, key: string, value: number) {
  if (key === 'cross') { s.crossfader = value; return }
  const [deck, field, band] = key.split('.') as [Deck, string, string?]
  const d = s[deck]
  if (!d) return
  if (field === 'fader') d.fader = value
  else if (field === 'rate') d.rate = value
  else if (field === 'eq' && band) d.eq[Number(band) as 0 | 1 | 2] = value
}

export const outName = (o: string) => o === 'default' ? 'Automatic (follows what\'s connected)' : o === 'null' ? 'No sound' : /earpiece/i.test(o) ? `${o} · quiet, for calls` : o
/** Outputs in a sensible order: the phone's call earpiece last, since it's too quiet for music. */
export const sortOutputs = (list: string[]) => [...list].sort((a, b) => Number(/earpiece/i.test(a)) - Number(/earpiece/i.test(b)))
function readOut(k: string) { try { return localStorage.getItem(`amp.dj.out.${k}`) ?? 'default' } catch { return 'default' } }
function saveOut(k: string, v: string) { try { localStorage.setItem(`amp.dj.out.${k}`, v) } catch { /* private mode */ } }

// Say what went wrong in plain words, and keep the engine's own reason after it so a problem can
// be told apart (a load that failed is not an output that failed).
function explain(what: string, message: string) {
  const why = message ? ` (${message.replace(/\.$/, '')})` : ''
  if (/permission|grant/i.test(message)) return `${message} Check DJ permissions in Manage add-ons.`
  if (what === 'load' || what === 'load_stems') return `Couldn't load that song${why}. It may have moved or be in a format the DJ can't read.`
  if (/output|device|stream|sink/i.test(message)) return `The DJ couldn't play sound${why}. Tap Outputs at the top of this screen and pick the speaker or your headphones.`
  return message || 'That didn\'t work.'
}

export const dj = new DjStore()

export function time(seconds: number) {
  const s = Math.max(0, Math.round(seconds))
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`
}
