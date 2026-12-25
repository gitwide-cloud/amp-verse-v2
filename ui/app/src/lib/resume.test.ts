import { expect, it, vi, beforeEach } from 'vitest'
import type { PlaybackMemory } from '@amp/api/player'
import { call } from './engine'
import { readMemory, resumeSaved } from './resume'

vi.mock('./engine', () => ({ call: vi.fn() }))
const request = vi.mocked(call)
beforeEach(() => { request.mockReset() })

const track: PlaybackMemory = {
  owner: 'music', id: 'b', seconds: 43, ids: ['a', 'b'], queue_index: 1,
  list_id: 'mix', smart: false, shuffle: true, repeat: 'all',
}

it('browsing reads only the requested owner and never starts playback', async () => {
  request.mockResolvedValue({ music: track, bookshelf: null, podcasts: null })
  expect(await readMemory('music')).toEqual(track)
  expect(await readMemory('podcasts')).toBeNull()
  expect(await readMemory('bookshelf')).toBeNull()
  expect(request.mock.calls).toEqual(Array(3).fill(['player', 'memory']))
})

it.each(['music', 'bookshelf', 'podcasts'] as const)('explicit resume restores %s before playing', async owner => {
  await resumeSaved({ ...track, owner })
  expect(request.mock.calls).toEqual([['player', 'restore', { owner, id: 'b' }], ['player', 'play']])
})

it('never plays the previous source when a saved item cannot be opened', async () => {
  request.mockRejectedValue(new Error('Unavailable'))
  await expect(resumeSaved(track)).rejects.toThrow('Unavailable')
  expect(request).toHaveBeenCalledTimes(1)
})
