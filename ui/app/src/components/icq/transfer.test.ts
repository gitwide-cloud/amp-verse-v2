import { expect, it, vi } from 'vitest'
import { icq } from './api'
import { receivedFolders } from './transfer'

vi.mock('./api', () => ({ icq: vi.fn() }))

it('lists folders by owner, fetching only links before a person is opened', async () => {
  const folders = Array.from({length:100}, (_,i) => ({owner:String(i),link:i+5}))
  const last = {owner:'mom',link:120}
  vi.mocked(icq).mockResolvedValueOnce({folders}).mockResolvedValueOnce({folders:[last]})
  expect(await receivedFolders()).toEqual([...folders,last])
  expect(vi.mocked(icq).mock.calls).toEqual([
    ['folder',{action:'received',after:0}],
    ['folder',{action:'received',after:104}]
  ])
})
