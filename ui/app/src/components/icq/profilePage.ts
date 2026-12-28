export interface List { id: string, name: string, kind: 'playlist' | 'crate', smart: boolean }
export interface Page { lists: List[], books: string[] }
export interface Manifest { m3u: string, source?: string, revision: string, total: number, count: number }

export function tracks(page: Manifest) {
  const lines = page.m3u.split(/\r?\n/)
  if (lines.shift() !== '#EXTM3U') throw Error('Invalid playlist.')
  return lines.filter(Boolean).map(line => {
    if (!line.startsWith('amp://song/')) throw Error('Unsupported playlist entry.')
    const id = decodeURIComponent(line.slice('amp://song/'.length))
    if (!id || /[\r\n\0]/.test(id) || id.startsWith('server:')) throw Error('Invalid song ID.')
    return page.source ? 'server:' + page.source + ':' + id : id
  })
}