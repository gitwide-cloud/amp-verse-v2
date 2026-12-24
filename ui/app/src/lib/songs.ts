// Looks up song titles for lists that only carry ids (playlists, the queue). Cached per session.
import { call } from './engine'

export interface SongInfo { id: string, title: string, artist: string, missing?: boolean }
const cache = new Map<string, Promise<SongInfo>>()

export function songInfo(id: string): Promise<SongInfo> {
  let hit = cache.get(id)
  if (!hit) {
    hit = call<{ title: string, tags: { artist?: string | null } }>('library', 'song', { id })
      .then(s => ({ id, title: s.title, artist: s.tags.artist ?? 'Unknown artist' }))
      .catch(() => ({ id, title: 'Missing song', artist: 'Not in the library any more', missing: true }))
    cache.set(id, hit)
  }
  return hit
}

/** Look up many ids, at most 8 at a time so a big playlist doesn't flood the engine. */
export async function songInfos(ids: string[]): Promise<SongInfo[]> {
  const out: SongInfo[] = new Array(ids.length)
  let next = 0
  async function worker() { while (next < ids.length) { const i = next++; out[i] = await songInfo(ids[i]) } }
  await Promise.all(Array.from({ length: Math.min(8, ids.length) }, worker))
  return out
}

export function forget(id: string) { cache.delete(id) }

/** Every song id in the library (or those matching a search), a page of 1,000 at a time, up to 20,000. */
export async function allSongIds(query = ''): Promise<string[]> {
  const out: string[] = []
  for (let offset = 0; offset < 20_000; offset += 1000) {
    const page = await call<{ songs: { id: string }[], total: number }>('library', 'songs', { query, offset, limit: 1000 })
    out.push(...page.songs.map(s => s.id))
    if (out.length >= page.total || !page.songs.length) break
  }
  return out
}
