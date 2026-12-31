import { expect, it, vi } from 'vitest'
import { call } from './engine'
import { dj } from './dj.svelte'
import { player } from './player.svelte'
import { songInfos, forget } from './songs'

vi.mock('./engine', () => ({ call: vi.fn(), EngineError: Error }))

it('keeps playlist labels through lookup failure and accepts late state titles only for the current song', async () => {
  const id = 'server:test:one'
  await songInfos([id], [{ id, title: 'First', artist: 'Artist' }])
  let state = { state: 'playing', song: id, queue_index: 0, title: '' }
  vi.mocked(call).mockImplementation(async (engine, action) => {
    if (engine === 'library') throw new Error('offline')
    return action === 'state' ? state : { ids: [], volume: 1, seconds: 0, duration: 30 }
  })
  await player.refresh()
  expect(player.now).toMatchObject({ title: 'First', artist: 'Artist' })
  state = { ...state, song: 'server:test:two', queue_index: 1 }
  await player.refresh()
  await songInfos([id], [{ id, title: 'First updated', artist: null }])
  expect(player.now?.title).not.toBe('First updated')
  state.title = 'Second'
  await player.refresh()
  expect(player.now?.title).toBe('Second')
  forget(id)
  forget(state.song)
})
it('uses the first stream label without looking up the song again', async () => {
  vi.mocked(call).mockClear().mockImplementation(async (_, action) =>
    action === 'state' ? { song: 'server:test:three', state: 'playing', queue_index: 2, title: 'Third', artist: 'Band' }
      : { ids: [], seconds: 0, duration: 180, volume: 1 })
  await player.refresh()
  expect(player.now).toMatchObject({ title: 'Third', artist: 'Band' })
  expect(vi.mocked(call).mock.calls.some(([engine]) => engine === 'library')).toBe(false)
})

it('sends the original list and shuffle preference together without reordering the previous queue', async () => {
  vi.mocked(call).mockClear().mockResolvedValue(null)
  const ids = ['a', 'b', 'c', 'd']
  await player.playAll(ids, true)
  expect(vi.mocked(call).mock.calls).toEqual([
    ['player', 'set_queue', { ids: ['a', 'b', 'c', 'd'], start: 0, source: 'all', shuffle: true }],
    ['player', 'play', { queue_index: 0 }],
  ])
})

it('hands a newly created station to manual DJ and AI before the catalog catches up', async () => {
  vi.stubGlobal('location', { hash: '' })
  try {
    vi.mocked(call).mockClear().mockResolvedValue({ running: true, manual: false })
    await dj.openManual({ id: 'new', name: 'New mix', smart: true, kind: 'playlist' })
    expect(dj.manualSource).toMatchObject({ id: 'new', kind: 'smart' })
    expect(location.hash).toBe('/dj')
    dj.manualSource = null
    dj.warming = false
    location.hash = ''
    await dj.openAi('new', 'smart', 'basic')
    expect(call).toHaveBeenCalledWith('dj.ai', 'start', expect.objectContaining({ playlist_id: 'new', source_type: 'smart' }))
    expect(location.hash).toBe('/dj')
  } finally {
    vi.unstubAllGlobals()
  }
})

it('dismisses manual decks and borrowed or requested songs without changing lists', async () => {
  const state = dj.state, plan = dj.plan
  try {
    dj.state = { manual: true, a: { song: 'playing' }, b: { song: 'upcoming' } } as typeof dj.state
    dj.plan = {
      running: true, manual: false, current: 'playing', safe_mode: false, hold: false, ready: true,
      next: [{ deck: 'b', song: 'upcoming', request: null, at_seconds: 10, duration: 4, cue_seconds: 0, safe_mode: false }],
    }
    vi.mocked(call).mockClear().mockResolvedValue(null)
    await dj.dislike('a')
    expect(call).toHaveBeenCalledWith('dj', 'pause', { deck: 'a', song: 'playing', dismiss: true })
    dj.state!.manual = false
    await dj.dislike('b')
    expect(call).toHaveBeenCalledWith('dj.ai', 'skip_next', { index: 0, song: 'upcoming', dislike: true })
    await dj.dislike('a')
    expect(call).toHaveBeenCalledWith('dj.ai', 'skip', expect.objectContaining({ song: 'playing', dislike: true }))
    expect(call).toHaveBeenCalledTimes(3)
    vi.mocked(call).mockResolvedValueOnce({ editable_source: 'own-list' })
    await dj.dislike('a')
    expect(call).toHaveBeenLastCalledWith('playlists', 'dislike', { id: 'own-list', song: 'playing' })
    vi.mocked(call).mockClear().mockRejectedValueOnce(new Error('Deck changed'))
    await dj.dislike('b')
    expect(call).toHaveBeenCalledTimes(1)
  } finally {
    dj.state = state
    dj.plan = plan
  }
})
