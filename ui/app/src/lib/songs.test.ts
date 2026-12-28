import { expect, it, vi } from 'vitest'
import { call } from './engine'
import { songInfos } from './songs'

vi.mock('./engine', () => ({ call: vi.fn() }))

it('opens the first page without per-song requests and preserves missing and repeated positions', async () => {
  const label = { id: 'a', title: 'A', artist: null }
  const rows = await songInfos(['a', 'b', 'a'], [label])
  expect(rows.map(row => row.title)).toEqual(['A', 'Song unavailable', 'A'])
  expect(call).not.toHaveBeenCalled()
  vi.mocked(call).mockResolvedValueOnce({ songs: [label] })
  await songInfos(['a', 'a'])
  expect(call).toHaveBeenCalledExactlyOnceWith('library', 'songs_by_ids', { ids: ['a'] })
})

it('keeps server IDs playable while the catalog is incomplete', async () => {
  const id = 'server:' + 'a'.repeat(64) + ':track'
  const rows = await songInfos([id, id], [])
  expect(rows.map(row => row.id)).toEqual([id, id])
  expect(rows.every(row => row.pending && !row.missing)).toBe(true)
})
