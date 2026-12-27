// Library screen data. These shapes follow the Phase B brief (library.songs / library.stats);
// they switch to the generated types in @amp/api once the Library engine exports them.
export type Analysis = 'done' | 'yours' | 'new_cues' | 'waiting' | 'running' | 'failed'

export interface SongRow {
  id: string
  title: string
  artist: string
  bpm: number | null
  key: string | null          // Camelot, e.g. "8A"
  genre?: string | null
  album?: string | null
  year?: string | null
  energy: number | null       // 1–10
  cues: number
  cues_yours: boolean         // Pedro set or edited the cues
  analysis: Analysis
  on: string[]                // devices holding the file: "This PC", "Home server"…
  art?: string | null         // artwork URL, or null for a color tile
  /** Who can see it (issue 139); null = follows the library default. */
  visibility?: 'public' | 'unlisted' | 'private' | null
  /** Content rating (issue 303): all, teen, explicit, adult or unrated. */
  rating?: string
}

export interface SongPage { songs: SongRow[], total: number, did_you_mean?: string | null }
export interface LibraryStats { deviceNames?: string[], songs: number, devices: number, analysed: number | null, waiting: number }

/**
 * The Library engine returns fewer fields than the screen can show (issue #7 asks for the rest).
 * Fill what's missing so the screen works with today's engine and lights up as fields arrive.
 */
export function toRow(r: Record<string, unknown>): SongRow {
  const str = (v: unknown) => (typeof v === 'string' && v ? v : null)
  const num = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? v : null)
  const path = str(r.path) ?? ''
  return {
    id: String(r.id),
    title: str(r.title) ?? (path.split(/[\\/]/).pop()?.replace(/\.[^.]+$/, '') || 'Untitled'),
    artist: str(r.artist) ?? 'Unknown artist',
    bpm: num(r.bpm), key: str(r.key), energy: num(r.energy),
    // Present only when the server sends them (issue 313), so the screen knows whether it can filter by them.
    ...('genre' in r ? { genre: str(r.genre) } : {}), ...('album' in r ? { album: str(r.album) } : {}),
    ...('year' in r ? { year: str(r.year) ?? (num(r.year) !== null ? String(r.year) : null) } : {}),
    cues: num(r.cues) ?? 0, cues_yours: r.cues_yours === true,
    analysis: (str(r.analysis) as Analysis | null) ?? 'waiting',
    on: Array.isArray(r.on) ? r.on.map(String) : [],
    art: str(r.art),
    ...(typeof r.rating === 'string' ? { rating: r.rating } : {}),
    visibility: r.visibility === 'public' || r.visibility === 'unlisted' || r.visibility === 'private' ? r.visibility : null,
  }
}
export function toStats(s: Record<string, unknown>): LibraryStats {
  const n = (v: unknown) => (typeof v === 'number' ? v : null)
  return { ...(Array.isArray(s.device_names) ? { deviceNames: s.device_names.filter(d => typeof d === 'string' && d) } : {}), songs: n(s.songs) ?? 0, devices: n(s.devices) ?? 1, analysed: n(s.analysed), waiting: n(s.waiting) ?? 0 }
}

export const analysisLabel: Record<Analysis, string> = {
  done: 'Analysed', yours: 'Your cues', new_cues: 'New cues found', waiting: 'Waiting',
  running: 'Analysing', failed: 'Failed',
}
export const analysisTone = {
  done: 'ok', yours: 'info', new_cues: 'danger', waiting: 'warn', running: 'accent', failed: 'danger',
} as const

/** Short device badge: "This PC" → PC, "Home server" → SRV, "Pedro's phone" → PH, "Living Room TV" → TV */
export function deviceShort(name: string) {
  const n = name.toLowerCase()
  if (/\bserver\b/.test(n)) return 'SRV'
  if (/\b(phone|pixel|iphone)\b/.test(n)) return 'PH'
  if (/\btv\b/.test(n)) return 'TV'
  if (/\b(pc|laptop|desktop|mac)\b/.test(n)) return 'PC'
  return name.replace(/[^a-z0-9 ]/gi, '').split(/\s+/).filter(Boolean).map(w => w[0]).join('').slice(0, 3).toUpperCase() || '?'
}

/** A steady color per song for the art tile when there's no artwork. */
const tiles = ['#b45309', '#0e7490', '#7c3aed', '#15803d', '#be123c', '#1d4ed8', '#a16207']
export function tileColor(id: string) {
  let h = 0
  for (const c of id) h = (h * 31 + c.charCodeAt(0)) >>> 0
  return tiles[h % tiles.length]
}
