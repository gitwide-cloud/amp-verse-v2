import { expect, it, vi } from 'vitest'
import { call } from './engine'
import { sharedAudioLink, sourceForLink } from './downloader-link'

vi.mock('./engine', () => ({ call: vi.fn() }))

it('accepts a share with a title and keeps the full URL without opening it', () => {
  const url = 'https://music.example/list?id=01&index=2'
  expect(sharedAudioLink('A playlist\n' + url)).toBe(url)
  for (const value of [undefined, {}, 'file:///storage/song', 'http://music.example/', 'https://user:pass@example.org/']) {
    expect(sharedAudioLink(value)).toBeNull()
  }
  expect(call).not.toHaveBeenCalled()
})

it('uses the matched provider even when another provider is listed first', async () => {
  const url = 'https://music.example/list'
  vi.mocked(call).mockResolvedValueOnce({ provider: 'music' })
  expect(await sourceForLink(url, ['other', 'music'])).toBe('music')
  expect(call).toHaveBeenCalledExactlyOnceWith('downloader', 'detect', { url })
})

it('does not route an unmatched link to the default source', async () => {
  for (const provider of [null, 'removed']) {
    vi.mocked(call).mockResolvedValueOnce({ provider })
    expect(await sourceForLink('https://unknown.example/list', ['other'])).toBeNull()
  }
})
