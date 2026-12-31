// Suggestions for a playlist or crate, worked out on this screen until the Playlists engine
// has playlists.suggest (issue 131). Scores library songs against the list's songs by artist,
// folder, energy and tempo, and says why in plain words.
import { bpmFits,camelotFits } from './camelot'
import { call } from './engine'

export interface Suggestion { song_id: string, reason: string }
interface Row { genre?:string|null,key?:string|null,id: string, artist?: string | null, path?: string | null, energy?: number | null, bpm?: number | null }

const LIMIT = 2000
const KNOWN = 'amp.lib.known'
let library: Promise<Row[]> | null = null
let loadedAt = 0

/** Library songs (first 2,000), cached for a minute. */
export function librarySongs(refresh=false): Promise<Row[]> {
  if (refresh || !library || Date.now() - loadedAt > 60_000) {
    loadedAt = Date.now()
    // The Library hands out at most 1,000 songs a page.
    library = (async () => {
      const out: Row[] = []
      for (let offset = 0; offset < LIMIT; offset += 1000) {
        const r = await call<{ songs: Row[], total: number }>('library', 'songs', { offset, limit: 1000 })
        out.push(...r.songs)
        if (out.length >= r.total || !r.songs.length) break
      }
      return out
    })().catch(() => { library = null; return [] })
  }
  return library
}

const folder = (p?: string | null) => (p ?? '').replace(/[\\/][^\\/]*$/, '')
const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`

/** Songs this device hasn't seen in the library before (none on the first visit). */
export function newSongIds(rows: Row[]): Set<string> {
  let known: string[] | null = null
  try { known = JSON.parse(localStorage.getItem(KNOWN) ?? 'null') } catch { /* private mode */ }
  if (!known) { markSeen(rows); return new Set() }
  const seen = new Set(known)
  return new Set(rows.filter(r => !seen.has(r.id)).map(r => r.id))
}
export function markSeen(rows: Row[]) {
  try { localStorage.setItem(KNOWN, JSON.stringify(rows.map(r => r.id))) } catch { /* private mode */ }
}

export function scoreSuggestions(rows: Row[], members: string[], opts: { last?:boolean, limit?: number, only?: Set<string> } = {}): Suggestion[] {
  const inList = new Set(members)
  const mine = rows.filter(r => inList.has(r.id))
  const last=mine.find(r=>r.id===members.at(-1))
  const genres=new Set(mine.map(s=>s.genre?.toLowerCase()).filter(Boolean))
  const artists = new Map<string, number>(), folders = new Map<string, number>()
  for (const r of mine) {
    if (r.artist) artists.set(r.artist.toLowerCase(), (artists.get(r.artist.toLowerCase()) ?? 0) + 1)
    const f = folder(r.path); if (f) folders.set(f, (folders.get(f) ?? 0) + 1)
  }
  const analysed = mine.filter(r => r.energy != null && r.bpm != null)
  const eMid = analysed.length ? analysed.reduce((a, r) => a + r.energy!, 0) / analysed.length : null
  const bMid = analysed.length ? analysed.reduce((a, r) => a + r.bpm!, 0) / analysed.length : null

  const out: (Suggestion & { score: number })[] = []
  for (const r of rows) {
    if (inList.has(r.id) || (opts.only && !opts.only.has(r.id))) continue
    if(opts.last && last){
      const tempo=bpmFits(r.bpm,last.bpm), key=camelotFits(r.key,last.key)
      const energy=r.energy!=null && last.energy!=null && Math.abs(r.energy-last.energy)<=2
      if(tempo||key||energy)out.push({song_id:r.id,score:(tempo?4:0)+(key?3:0)+(energy?2:0),reason:[tempo?'Tempo':'',key?'Key':'',energy?'Energy':''].filter(Boolean).join(' + ')+' match'})
      continue
    }
    const a = r.artist ? artists.get(r.artist.toLowerCase()) ?? 0 : 0
    const f = folders.get(folder(r.path)) ?? 0
    const sound = eMid != null && r.energy != null && r.bpm != null
      ? Math.max(0, 1 - Math.abs(r.energy - eMid) / 4) * 0.6 + Math.max(0, 1 - Math.abs(r.bpm - bMid!) / (bMid! * 0.12)) * 0.4 : 0
    const parts = [
      {s:r.genre && genres.has(r.genre.toLowerCase())?0.35:0,why:'Similar genre'},
      { s: a ? Math.min(1, a / 3) * 0.45 : 0, why: `Same artist as ${plural(a, 'song', 'songs')} here` },
      { s: sound * 0.4, why: 'Similar energy and tempo' },
      { s: f ? Math.min(1, f / 4) * 0.25 : 0, why: `Same folder as ${plural(f, 'song', 'songs')} here` },
    ]
    const score = parts.reduce((t, p) => t + p.s, 0)
    if (mine.length && score < 0.15) continue
    const top = parts.reduce((b, p) => (p.s > b.s ? p : b))
    out.push({ song_id: r.id, score, reason: !mine.length ? 'From your library' : opts.only ? `New in your library · ${top.why}` : top.why })
  }
  out.sort((x, y) => y.score - x.score)
  return out.slice(0, opts.limit ?? 8).map(({ song_id, reason }) => ({ song_id, reason }))
}
