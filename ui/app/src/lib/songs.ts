// Looks up song titles for lists that only carry ids (playlists, the queue). Cached per session.
import { SvelteMap } from 'svelte/reactivity'
import { call } from './engine'
import type { SongRow } from '@amp/api/library'

export type SongLabel = Pick<SongRow, 'id' | 'title' | 'artist'> & Partial<Pick<SongRow, 'bpm' | 'energy'>>
const missing = (id: string): SongInfo => id.startsWith('server:')
  ? { id, title: 'Server track', artist: 'Details pending', pending: true }
  : { id, title: 'Song unavailable', artist: 'No match in this device’s catalog', missing: true }

export interface SongInfo { id: string, title: string, artist: string, missing?: boolean, pending?: boolean }
const labels = new SvelteMap<string, SongLabel>()
export function rememberLabels(rows: Iterable<SongLabel>) {
  for (const row of rows) {
    if (!row.title?.trim() || row.title === 'Unknown song') continue
    const old = labels.get(row.id)
    labels.set(row.id, { id: row.id, title: row.title, artist: row.artist,
      bpm: row.bpm ?? old?.bpm, energy: row.energy ?? old?.energy })
  }
}
// Use only the local catalog already read by the UI. A lone skip is not a preference for a sound.
export function moodMatches(skips: string[]) {
  if (skips.length < 2) return skips
  const analyzed = (s?: SongLabel): s is SongLabel & { bpm: number, energy: number } =>
    !!s?.bpm && Number.isFinite(s.bpm) && !!s.energy && s.energy >= 1 && s.energy <= 10
  const examples = skips.map(id => labels.get(id)).filter(analyzed)
  if (examples.length < 2) return skips
  const result = new Set(skips)
  for (const row of labels.values()) {
    if (!analyzed(row) || result.has(row.id)) continue
    let matches = 0
    for (const sample of examples) {
      if (Math.abs(row.bpm - sample.bpm) <= 4 && Math.abs(row.energy - sample.energy) <= 1 && ++matches === 2) {
        result.add(row.id)
        break
      }
    }
    if (result.size >= skips.length + 64) break
  }
  return [...result]
}
export function songLabel(id: string) { return labels.get(id) }

const cache = new Map<string, Promise<SongInfo>>()

export function songInfo(id: string): Promise<SongInfo> {
  let hit = cache.get(id)
  if (!hit) {
    hit = call<{ title: string, tags: { artist?: string | null } }>('library', 'song', { id })
      .then(s => ({ id, title: s.title, artist: s.tags?.artist ?? 'Unknown artist' }))
      .catch(() => {
        if (cache.get(id) === hit) cache.delete(id)
        return missing(id)
      })
    cache.set(id, hit)
  }
  return hit
}

/** Match by ID so repeated and missing entries keep their playlist positions. */
export async function songInfos(ids: string[], included?: SongLabel[]): Promise<SongInfo[]> {
  const rows = new Map<string, SongLabel>()
  if (included) {
    for (const row of included) rows.set(row.id, row)
  } else {
    const unique = [...new Set(ids)]
    for (let i = 0; i < unique.length; i += 2000) {
      const page = await call<{ songs: SongLabel[] }>('library', 'songs_by_ids', { ids: unique.slice(i, i + 2000) })
      for (const row of page.songs) rows.set(row.id, row)
    }
  }
  rememberLabels(rows.values())
  return ids.map(id => {
    const row = rows.get(id)
    return row ? { id, title: row.title, artist: row.artist ?? 'Unknown artist' } : missing(id)
  })
}

export function forget(id: string) { cache.delete(id); labels.delete(id) }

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
