import { call } from './engine'
import { dj, type Style } from './dj.svelte'

export type Destination = 'Player' | 'DJ' | 'DJ AI'

export async function sendStation(song: { id: string, title: string }, target: Destination, style: Style = dj.prefs.style) {
  const name = Array.from(song.title.replace(/[\u0000-\u001f\u007f]/g, ' ')).slice(0, 60).join('') + ' Station'
  const station = { kind: 'similar', seed: song.id, sources: [{ type: 'All' }], sort: 'Auto', start: { type: 'Shuffle' } }
  const { id } = await call<{ id: string }>('playlists', 'create_smart', { name, station, filters: [], reuse: true })
  try {
    if (target === 'Player') {
      await call('playlists', 'play', { id, shuffle: false })
      return
    }
    if (target === 'DJ') {
      const { song_ids } = await call<{ song_ids: string[] }>('playlists', 'get', { id })
      if (!song_ids.length) throw new Error('Genius has no similar tracks yet.')
      const state = await call<{ a: { playing: boolean }, b: { playing: boolean } }>('dj', 'state')
      if (state.a.playing && state.b.playing) throw new Error('Both decks are playing. Stop one deck first.')
      await call('dj', 'load', { deck: state.a.playing ? 'b' : 'a', song: song_ids[0] })
    } else {
      await call('dj.ai', 'start', { playlist_id: id, energy_style: style, source_type: 'smart' })
      dj.setPrefs({ style })
    }
    dj.selectSource({ id, smart: true })
    location.hash = '/dj'
  } catch (e) {
    throw new Error('Station saved. ' + (e as Error).message)
  }
}
