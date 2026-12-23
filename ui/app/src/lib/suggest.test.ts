import { describe, expect, it } from 'vitest'
import { scoreSuggestions } from './suggest'

const rows = [
  { id: 'a1', artist: 'Ada', path: '/m/x/1.flac', energy: 8, bpm: 128 },
  { id: 'a2', artist: 'Ada', path: '/m/x/2.flac', energy: 7, bpm: 126 },
  { id: 'a3', artist: 'Ada', path: '/m/y/3.flac', energy: 2, bpm: 80 },
  { id: 'b1', artist: 'Bo', path: '/m/z/4.flac', energy: 8, bpm: 127 },
  { id: 'c1', artist: 'Cy', path: '/m/w/5.flac', energy: 1, bpm: 60 },
]

describe('suggestions worked out on the screen', () => {
  it('ranks by sound, then artist, and says why', () => {
    const s = scoreSuggestions(rows, ['a1', 'a2'])
    expect(s[0]!.song_id).toBe('b1')
    expect(s).toContainEqual({ song_id: 'a3', reason: 'Same artist as 2 songs here' })
    expect(s.map(x => x.song_id)).toContain('b1')
    expect(s.find(x => x.song_id === 'b1')!.reason).toBe('Similar energy and tempo')
    expect(s.map(x => x.song_id)).not.toContain('c1')
  })
  it('never suggests songs already in the list, and limits to new songs when asked', () => {
    expect(scoreSuggestions(rows, ['a1']).map(x => x.song_id)).not.toContain('a1')
    const only = scoreSuggestions(rows, ['a1', 'a2'], { only: new Set(['b1']) })
    expect(only).toEqual([{ song_id: 'b1', reason: 'New in your library · Similar energy and tempo' }])
  })
})
