import type { SourceKind } from './dj.svelte'
import { call } from './engine'

export interface DjSource { id: string, name: string, smart: boolean, kind?: SourceKind, owner?: string }
interface Mirror extends DjSource { owner_name: string, device_name?: string }

// Only read the local metadata mirror. playlists.list(as_profile) may fall back to a network request.
export async function djSources() {
  const [local, mirror] = await Promise.allSettled([
    call<DjSource[]>('playlists', 'list', {}),
    call<Mirror[]>('server', 'dj_sources', {}),
  ])
  const lists = local.status === 'fulfilled' && Array.isArray(local.value) ? [...local.value] : []
  if (mirror.status === 'fulfilled' && Array.isArray(mirror.value)) {
    const seen = new Set(lists.map(s => s.id))
    for (const s of mirror.value) {
      if (seen.has(s.id)) continue
      seen.add(s.id)
      const kind = s.smart ? 'smart' : s.kind
      lists.push({ ...s, kind, smart: kind === 'smart', name: [s.name, s.device_name || s.owner_name].filter(Boolean).join(' · ') })
    }
  }
  if (!lists.length && local.status === 'rejected') throw local.reason
  return lists
}

interface Page { song_ids: string[], total: number, next_offset: number }
export async function djSourcePage(source: DjSource, offset: number, limit = 100): Promise<Page> {
  const { owner, id } = source
  if (owner) return call<Page>('server', 'dj_sources', { owner, id, offset, limit })
  const page = await call<{song_ids: string[], total?: number}>('playlists', 'get', { id, offset, limit })
  const ids = page.song_ids.length > limit ? page.song_ids.slice(offset, offset + limit) : page.song_ids
  return { song_ids: ids, total: page.total ?? page.song_ids.length, next_offset: offset + ids.length }
}

export async function djSourceRows<T extends { id: string }>(ids: string[]) {
  if (!ids.length) return []
  const { songs } = await call<{ songs: T[] }>('library', 'songs_by_ids', { ids })
  const byId = new Map(songs.map(row => [row.id, row]))
  return ids.flatMap(id => byId.get(id) ?? [])
}