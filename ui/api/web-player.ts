import type { Announcement, Reply } from './types'

// Only the standalone HTTPS portal owns a local audio element. Embedded views control the host.
export function browserPlayer(audio: HTMLAudioElement, announce: (event: Announcement) => void) {
  let ids: string[] = []
  let index = -1
  let seq = 0
  let status = 'stopped'
  const state = () => ({ state: status, song: ids[index] ?? null, queue_index: index < 0 ? null : index })
  const position = () => ({ seconds: audio.currentTime, duration: Number.isFinite(audio.duration) ? audio.duration : 0 })
  const emit = (name: string, data: unknown) => announce({ engine: 'player', topic: 'player.' + name, data, seq: ++seq })
  const update = (next: string) => { status = next; emit('state', state()) }
  const valid = (i: unknown): i is number => typeof i === 'number' && Number.isInteger(i) && i >= 0 && i < ids.length
  function reset() {
    audio.pause()
    audio.removeAttribute('src')
    audio.load()
    update('stopped')
  }
  async function play(i: number) {
    if (!valid(i)) throw new Error('Choose a song to play.')
    const src = '/media/' + encodeURIComponent(ids[i])
    if (audio.getAttribute('src') !== src || audio.error) audio.src = src
    index = i
    await audio.play()
    update('playing')
  }
  audio.ontimeupdate = () => emit('position', position())
  audio.onpause = () => { if (status === 'playing' && audio.paused && !audio.ended) update('paused') }
  audio.onplaying = () => update('playing')
  audio.onerror = () => update('stopped')
  audio.onended = () => {
    if (valid(index + 1)) void play(index + 1).catch(() => update('stopped'))
    else update('stopped')
  }
  return async (id: number, method: string, params: unknown): Promise<Reply> => {
    const p = (params ?? {}) as Record<string, unknown>
    const ok = (value: unknown): Reply => ({ id, ok: value })
    try {
      switch (method) {
        case 'state': return ok(state())
        case 'position': return ok(position())
        case 'queue': return ok({ ids })
        case 'settings': return ok({ volume: audio.volume })
        case 'set_volume':
          if (typeof p.volume !== 'number' || !(p.volume >= 0 && p.volume <= 1)) break
          audio.volume = p.volume
          return ok(null)
        case 'play':
          if (typeof p.song === 'string') {
            ids = [p.song]
            emit('queue', { ids })
            await play(0)
          } else await play(valid(p.queue_index) ? p.queue_index : index)
          return ok(null)
        case 'set_queue':
        case 'enqueue': {
          if (!Array.isArray(p.ids) || !p.ids.every(s => typeof s === 'string' && s.length)) break
          if (method === 'set_queue') {
            ids = [...p.ids]
            index = valid(p.start) ? p.start : ids.length ? 0 : -1
            reset()
          } else {
            ids.splice(p.position === 'next' ? index + 1 : ids.length, 0, ...p.ids)
            if (index === -1 && ids.length) index = 0
          }
          emit('queue', { ids })
          return ok(null)
        }
        case 'pause': audio.pause(); update('paused'); return ok(null)
        case 'stop': reset(); return ok(null)
        case 'seek':
          if (typeof p.seconds !== 'number' || !Number.isFinite(p.seconds) || p.seconds < 0) break
          audio.currentTime = p.seconds
          return ok(null)
        case 'next': await play(index + 1); return ok(null)
        case 'previous': await play(Math.max(0, index - 1)); return ok(null)
        default: return { id, error: { code: 'not_implemented', message: 'This control is unavailable in the web player.' } }
      }
      return { id, error: { code: 'bad_params', message: 'Check the playback settings.' } }
    } catch {
      update('stopped')
      return { id, error: { code: 'failed', message: 'Could not play this song. Check your connection and audio format.' } }
    }
  }
}