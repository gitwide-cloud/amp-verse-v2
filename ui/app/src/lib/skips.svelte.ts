// Songs switched to "skip": left out of Play all, Shuffle and playing on from a list (a voice memo,
// a clip). Tapping a skipped song still plays it. Saved on this device now; the library keeps it for
// every device once it has library.set_skip (issue 159).
import { call } from './engine'

const KEY = 'amp.skip'
class Skips {
  ids: Set<string> = $state(read())
  has(id: string) { return this.ids.has(id) }
  toggle(id: string) { this.set([id], !this.ids.has(id)) }
  set(ids: string[], skip: boolean) {
    const next = new Set(this.ids)
    for (const id of ids) { if (skip) next.add(id); else next.delete(id) }
    this.ids = next
    try { localStorage.setItem(KEY, JSON.stringify([...next])) } catch { /* private mode */ }
    call('library', 'set_skip', { ids, skip }).catch(() => { /* kept on this device until the library has it */ })
  }
  /** The ids to queue: skipped songs left out, except the one the person tapped. */
  playable(ids: string[], keep?: string) { return ids.filter(id => id === keep || !this.ids.has(id)) }
}
function read(): Set<string> { try { return new Set(JSON.parse(localStorage.getItem(KEY) ?? '[]')) } catch { return new Set() } }
export const skips = new Skips()
