import { it, expect } from 'vitest'
import { tracks } from './profilePage'
it('preserves order and duplicates, scopes playback to the paired server and rejects arbitrary URLs', () => {
  const page = { m3u:'#EXTM3U\namp://song/%61\namp://song/b\namp://song/a\n', source:'nas', revision:'1', total:3, count:3 }
  expect(tracks(page)).toEqual(['server:nas:a','server:nas:b','server:nas:a'])
  expect(() => tracks({...page,m3u:'#EXTM3U\nhttps://other/'})).toThrow()
})