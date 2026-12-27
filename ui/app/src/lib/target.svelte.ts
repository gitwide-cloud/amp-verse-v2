// The playlist songs get added to from Library › Songs (issue 360 "Adding to"). Remembered on this
// device; + on a song row and drops onto the mini editor both go here.
import { call } from './engine'

const KEY = 'amp.library.target'
class Target {
  id: string | null = $state(null)
  /** Bumps after every change so the mini editor reloads. */
  version = $state(0)
  constructor() { try { this.id = localStorage.getItem(KEY) } catch { /* private mode */ } }
  set(id: string | null) {
    this.id = id
    try { if (id) localStorage.setItem(KEY, id); else localStorage.removeItem(KEY) } catch { /* private mode */ }
  }
  async add(ids: string[]) {
    if (!this.id || !ids.length) throw new Error('Pick a playlist to add to first.')
    await call('playlists', 'add', { id: this.id, song_ids: ids })
    this.version++
  }
}
export const target = new Target()
