// Likes (the heart): your liked songs live in your own playlist called "Likes", so they follow
// your profile, work with today's engines and can be a source for smart playlists. Issue 353
// asks the engine for a real per-profile favorite flag with a smart-list filter and sort.
import { call } from './engine'

const NAME = 'Likes'
interface Summary { id: string, name: string, smart: boolean, kind?: string }

class Likes {
  ids: Set<string> = $state(new Set())
  list: string | null = $state(null)
  ready = $state(false)
  private order: string[] = []
  private loading: Promise<void> | null = null

  load(force = false) {
    if (this.loading && !force) return this.loading
    this.loading = (async () => {
      try {
        const lists = await call<Summary[]>('playlists', 'list', {})
        const mine = lists.find(l => l.name === NAME && !l.smart && (l.kind ?? 'playlist') === 'playlist')
        this.list = mine?.id ?? null
        this.order = mine ? (await call<{ song_ids: string[] }>('playlists', 'get', { id: mine.id })).song_ids : []
        this.ids = new Set(this.order)
      } catch { /* no playlists engine: hearts stay empty */ }
      this.ready = true
    })()
    return this.loading
  }
  has(id: string) { return this.ids.has(id) }

  /** Like or unlike a song. Returns the new state. */
  async toggle(id: string): Promise<boolean> {
    await this.load()
    if (this.ids.has(id)) {
      const positions = this.order.flatMap((s, i) => (s === id ? [i] : []))
      if (this.list && positions.length) await call('playlists', 'remove', { id: this.list, positions })
      this.order = this.order.filter(s => s !== id)
      const next = new Set(this.ids); next.delete(id); this.ids = next
      return false
    }
    if (!this.list) this.list = (await call<{ id: string }>('playlists', 'create', { name: NAME })).id
    await call('playlists', 'add', { id: this.list, song_ids: [id] })
    this.order = [...this.order, id]
    this.ids = new Set([...this.ids, id])
    return true
  }
}

export const likes = new Likes()
