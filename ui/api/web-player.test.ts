import { test, expect, vi } from 'vitest'
import { browserPlayer } from './web-player'

test('portal plays scoped media locally, seeks and advances', async () => {
  const audio = { pause: vi.fn(), load: vi.fn(), removeAttribute: vi.fn(), getAttribute: () => '', play: vi.fn(), src: '', currentTime: 0 }
  const emit = vi.fn()
  const call = browserPlayer(audio as unknown as HTMLAudioElement, emit)
  await call(1, 'set_queue', { ids: ['a/b', 'two'], start: 0 })
  await call(2, 'play', {})
  expect(audio.src).toEqual('/media/a%2Fb')
  await call(3, 'seek', {seconds: 9})
  expect(audio.currentTime).toEqual(9)
  await call(4, 'next', {})
  expect(audio.src).toEqual('/media/two')
  expect(await call(5, 'state', {})).toMatchObject({ok: {state: 'playing', song: 'two', queue_index: 1}})
  expect(emit).toHaveBeenCalledWith(expect.objectContaining({topic: 'player.queue'}))
  expect(await call(6, 'set_volume', {volume: 2})).toHaveProperty('error')
})