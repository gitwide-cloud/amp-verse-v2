// Keep the existing Likes playlist readable by stations and older clients.
import { call, listen } from './engine'

const NAME = 'Likes'
interface Summary { id: string, name: string, smart: boolean, kind?: string }

class Likes {
  private ids: Set<string> = $state(new Set())
  private list: string | null = null
  private order: string[] = []
  private loading: Promise<void> | null = null
  private ready = false
  busy = $state(false)
  error = $state('')

  start() {
    this.ready = false
    void this.load()
    return listen(['playlists.changed'], a => {
      const id = (a.data as { id?: string })?.id
      if (this.list && id && id !== this.list) return
      this.ready = false
      if (!this.busy) void this.load()
    })
  }

  private async read() {
    const lists = await call<Summary[]>('playlists', 'list', {})
    const mine = lists.find(l => l.name.toLowerCase() === NAME.toLowerCase() && !l.smart && (l.kind ?? 'playlist') === 'playlist')
    const order = mine ? (await call<{ song_ids: string[] }>('playlists', 'get', { id: mine.id })).song_ids : []
    this.list = mine?.id ?? null
    this.order = order
    this.ids = new Set(order)
    this.ready = true
  }

  private load() {
    if (this.ready) return Promise.resolve()
    return this.loading ??= this.read().catch(() => { this.ready = false }).finally(() => { this.loading = null })
  }

  get favorites() { return [...this.ids] }
  has(id: string) { return this.ids.has(id) }

  async toggle(id: string): Promise<boolean> {
    if (this.busy) return this.has(id)
    this.busy = true
    this.error = ''
    try {
      await this.loading
      // A failed lookup must never create a duplicate Likes playlist.
      if (!this.ready) await this.read()
      const liked = this.has(id)
      if (!this.list) this.list = (await call<{ id: string }>('playlists', 'create', { name: NAME })).id
      if (liked) {
        const positions = this.order.flatMap((s, i) => s === id ? [i] : [])
        await call('playlists', 'remove', { id: this.list, positions })
        this.order = this.order.filter(s => s !== id)
      } else {
        await call('playlists', 'add', { id: this.list, song_ids: [id] })
        this.order = [...this.order, id]
      }
      this.ids = new Set(this.order)
      return !liked
    } catch (e) {
      this.ready = false
      this.error = (e as Error).message || 'Could not update Likes.'
      throw e
    } finally {
      this.busy = false
      if (!this.ready) void this.load()
    }
  }
}

export const likes = new Likes()
