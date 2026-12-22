// Made-up songs for /dev/kit only, so screens can be checked before the engines land.
import type { LibraryStats, SongPage, SongRow } from '../../../lib/library'

const devices = ['This PC', 'Home server', "Pedro's phone", 'Living Room TV']
const states = ['yours', 'done', 'yours', 'new_cues', 'waiting', 'done', 'done', 'waiting', 'yours'] as const
const rows: [number[], number, string, number, number][] = [
  [[0, 1], 124, '8A', 8, 8], [[1, 2], 126, '9A', 6, 6], [[0, 1, 2], 124, '8A', 9, 8], [[1], 128, '10B', 7, 5],
  [[1, 3], 122, '7A', 4, 0], [[0], 120, '5A', 3, 4], [[1, 2], 130, '11A', 9, 8], [[1], 118, '4B', 5, 0], [[0, 1], 125, '8B', 7, 7],
]
export const songs: SongRow[] = rows.map(([on, bpm, key, energy, cues], i) => ({
  id: `fixture-${i + 1}`, title: `Song title ${i + 1}`, artist: 'Artist name', bpm, key, energy, cues,
  cues_yours: states[i] === 'yours', analysis: states[i], on: on.map(d => devices[d]), art: null,
}))

export const fixture = {
  songs: async ({ query }: { query: string }): Promise<SongPage> => {
    const q = query.trim().toLowerCase()
    const hit = songs.filter(s => !q || `${s.title} ${s.artist}`.toLowerCase().includes(q))
    return { songs: hit, total: hit.length }
  },
  stats: async (): Promise<LibraryStats> => ({ songs: 4812, devices: 4, analysed: 2418, waiting: 38 }),
}
