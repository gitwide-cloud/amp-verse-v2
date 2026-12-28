import { call } from './engine'
import { linkedDeviceName } from './profiles'
import { player } from './player.svelte'

export interface PlaybackSession {
  device: string
  name: string
  id: string
  title: string
  artist: string
  seconds: number
  playing: boolean
  canTransfer: boolean
}
type Current = Omit<PlaybackSession, 'device' | 'name'>
type Reply = { sessions: PlaybackSession[], host: boolean, pause?: string }
type State = { song: string | null, state: string }

const controlEnabled = () => call<{ on: boolean }>('remote', 'control_status')
  .then(r => r.on === true).catch(() => false)
const validSong = (id: string, host: boolean) => typeof id === 'string' && (host
  ? /^[a-zA-Z0-9._-]{1,512}$/.test(id)
  : /^server:[0-9a-f]{64}:[a-zA-Z0-9._-]{1,512}$/.test(id))
const active = (id: string) => call<State>('player', 'state')
  .then(s => s.song === id && s.state === 'playing')

const unavailable = 'Could not reach playback on your other devices.'

class PlaybackSessions {
  sessions: PlaybackSession[] = $state([])
  available = $state(false)
  busy = $state(false)
  error = $state('')
  private host = false
  private pending?: Promise<void>

  start() {
    player.start()
    void this.refresh()
    const timer = setInterval(() => void this.refresh(), 5000)
    return () => clearInterval(timer)
  }

  refresh() {
    if (this.busy) return Promise.resolve()
    return this.pending ??= this.poll().finally(() => { this.pending = undefined })
  }

  private async poll() {
    try {
      const item = player.now
      let current: Current | null = null
      if (item?.kind === 'song' && item.id === player.song && player.status !== 'stopped'
        && validSong(item.id, this.host)) {
        const canTransfer = await controlEnabled()
        if (player.song === item.id) {
          current = { id: item.id, title: item.title, artist: item.artist,
            seconds: player.seconds, playing: player.status === 'playing', canTransfer }
        }
      }
      const r = await call<Reply>('server', 'playback_sessions', { current })
      if (!Array.isArray(r?.sessions)) throw new Error()
      this.host = r.host === true
      this.sessions = r.sessions.filter(s => validSong(s.id, this.host) && Number.isFinite(s.seconds) && s.seconds >= 0)
        .map(s => ({ ...s, name: linkedDeviceName(s.device) || s.name }))
      this.available = true
      if (this.error === unavailable) this.error = ''
      if (r.pause && r.pause === current?.id && current.playing && current.canTransfer
        && player.song === r.pause && await controlEnabled() && await active(r.pause)) {
        await call('player', 'pause', { song: r.pause })
      }
    } catch {
      this.sessions = []
      this.available = false
      this.error = unavailable
    }
  }

  join(session: PlaybackSession) { return this.listen(session, false) }
  transfer(session: PlaybackSession) { return this.listen(session, true) }

  private async listen(session: PlaybackSession, transfer: boolean) {
    if (this.busy) return
    this.busy = true
    this.error = ''
    try {
      await this.pending
      // Ask again at tap time. The song or remote permission can change while the picker is open.
      const { sessions, host } = await call<Reply>('server', 'playback_sessions')
      const live = sessions.find(s => s.device === session.device && s.id === session.id)
      if (!live || !validSong(live.id, host === true) || !Number.isFinite(live.seconds) || live.seconds < 0
        || (transfer && (!live.canTransfer || !live.playing))) {
        this.error = 'Playback changed on the other device. Choose a session again.'
        return
      }
      await call('player', 'play', { song: live.id, seconds: live.seconds })
      const canTransfer = await controlEnabled()
      const { seconds } = await call<{ seconds: number }>('player', 'position')
      if (!Number.isFinite(seconds) || Math.abs(seconds - live.seconds) > 3 || !await active(live.id)) {
        this.error = 'Could not confirm playback on this device.'
        return
      }
      if (transfer) {
        await call('server', 'playback_sessions', {
          current: { id: live.id, title: live.title, artist: live.artist, seconds, playing: true, canTransfer },
          transfer: { device: live.device, id: live.id },
        })
      }
    } catch {
      this.error = transfer ? 'Could not transfer playback. Check both devices.' : 'Could not join this song.'
    } finally {
      this.busy = false
    }
  }
}

export const playbackSessions = new PlaybackSessions()
