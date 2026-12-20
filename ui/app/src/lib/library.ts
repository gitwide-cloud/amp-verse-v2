// Library screen data. These shapes follow the Phase B brief (library.songs / library.stats);
// they switch to the generated types in @amp/api once the Library engine exports them.
export type Analysis = 'done' | 'yours' | 'new_cues' | 'waiting' | 'running' | 'failed'

export interface SongRow {
  id: string
  title: string
  artist: string
  bpm: number | null
  key: string | null          // Camelot, e.g. "8A"
  energy: number | null       // 1–10
  cues: number
  cues_yours: boolean         // Pedro set or edited the cues
  analysis: Analysis
  on: string[]                // devices holding the file: "This PC", "Home server"…
  art?: string | null         // artwork URL, or null for a color tile
}

export interface SongPage { songs: SongRow[], total: number }
export interface LibraryStats { songs: number, devices: number, analysed: number, waiting: number }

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
