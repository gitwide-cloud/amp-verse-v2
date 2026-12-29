import { player } from './player.svelte'
import { call } from './engine'
import { dj, type Style } from './dj.svelte'

export type Destination = 'Player' | 'DJ' | 'DJ AI'

export async function sendStation(song: { id: string, title: string }, target: Destination, style: Style = dj.prefs.style) {
  const name = Array.from(song.title.replace(/[\u0000-\u001f\u007f]/g, ' ')).slice(0, 60).join('') + ' Station'
  const station = { kind: 'similar', seed: song.id, sources: [{ type: 'All' }], sort: 'Auto', start: { type: 'Shuffle' } }
  const { id } = await call<{ id: string }>('playlists', 'create_smart', { name, station, filters: [], reuse: true })
  try {
    if (target === 'Player') {
      await player.playList({ id, shuffle: false }, 'smart', name)
      return
    }
    if (target === 'DJ') await dj.openManual({ id, smart: true })
    else await dj.openAi(id, 'smart', style)
  } catch (e) {
    throw new Error('Station saved. ' + (e as Error).message)
  }
}
