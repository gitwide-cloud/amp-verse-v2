import { beforeEach, expect, it, vi } from 'vitest'
import { call } from './engine'
import { player } from './player.svelte'
import { playbackSessions as sessions } from './playbackSessions.svelte'

vi.mock('./profiles', () => ({ linkedDeviceName: (id:string) => id === 'one' ? 'Yellow phone' : undefined }))
vi.mock('./engine', () => ({ call: vi.fn() }))
vi.mock('./player.svelte', () => ({ player: {} }))

const id = 'server:' + 'a'.repeat(64) + ':song'
const live = { id, title: 'Song', artist: 'Band', device: 'one', name: 'Kitchen', playing: true, canTransfer: true, seconds: 24 }
const request = vi.mocked(call)
beforeEach(() => {
  request.mockReset()
  Object.assign(player, { song: id, status: 'playing', seconds: 24, now: { ...live, kind: 'song' } })
})

it('uses mirrored labels only for sessions authorized by the server', async () => {
  request.mockResolvedValueOnce({ on: false }).mockResolvedValueOnce({ sessions: [live] })
  await sessions.refresh()
  expect(sessions.sessions).toEqual([{ ...live, name: 'Yellow phone' }])
  request.mockResolvedValueOnce({ on: false }).mockResolvedValueOnce({ sessions: [] })
  await sessions.refresh()
  expect(sessions.sessions).toEqual([])
})

it('joins at the latest position, leaving the source alone', async () => {
  request.mockResolvedValueOnce({ sessions: [live] }).mockResolvedValueOnce(null)
    .mockResolvedValueOnce({ on: false }).mockResolvedValueOnce({ seconds: 24 })
    .mockResolvedValueOnce({ state: 'playing', song: id })
  await sessions.join({ ...live, seconds: 15 })
  expect(sessions.error).toBe('')
  expect(request).toHaveBeenCalledWith('player', 'play', { song: id, seconds: 24 })
  expect(request.mock.calls.filter(([engine]) => engine === 'server')).toHaveLength(1)
})

it('only requests a transfer if the same song is playing locally and the source still permits it', async () => {
  request.mockResolvedValueOnce({ sessions: [{ ...live, canTransfer: false }] })
  await sessions.transfer(live)
  expect(request).toHaveBeenCalledTimes(1)
  for (const song of ['other', id]) {
    request.mockReset()
    request.mockResolvedValueOnce({ sessions: [live] }).mockResolvedValueOnce(null)
      .mockResolvedValueOnce({ on: false }).mockResolvedValueOnce({ seconds: 24 })
      .mockResolvedValueOnce({ state: 'playing', song })
    await sessions.transfer(live)
    const transfers = request.mock.calls.filter(([, , p]) => p && typeof p === 'object' && 'transfer' in p)
    expect(transfers).toHaveLength(song === id ? 1 : 0)
  }
})

it('checks remote control again before honoring a pause and never pauses a different song', async () => {
  for (const enabled of [false, true]) {
    request.mockReset()
    request.mockResolvedValueOnce({ on: true }).mockResolvedValueOnce({ sessions: [], pause: id })
      .mockResolvedValueOnce({ on: enabled }).mockResolvedValueOnce({ state: 'playing', song: id })
    await sessions.refresh()
    expect(request.mock.calls.some(([, m]) => m === 'pause')).toBe(enabled)
    if (enabled) expect(request).toHaveBeenCalledWith('player', 'pause', { song: id })
  }
  request.mockReset()
  request.mockResolvedValueOnce({ on: true }).mockResolvedValueOnce({ sessions: [], pause: id + 'x' })
  await sessions.refresh()
  expect(request).toHaveBeenCalledTimes(2)
})

it('clears playback when a private local song is playing on a client', async () => {
  Object.assign(player, { song: 'local', now: { ...live, kind: 'song', id: 'local' } })
  request.mockResolvedValueOnce({ sessions: [] })
  await sessions.refresh()
  expect(request).toHaveBeenCalledExactlyOnceWith('server', 'playback_sessions', { current: null })
})
