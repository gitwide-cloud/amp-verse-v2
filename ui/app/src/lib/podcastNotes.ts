import { call } from './engine'

type Item = { episode: { id: string }, note: string }
export type PodcastMark = { id: string, at: number, note: string }
const prefix = 'AMP bookmarks v1\n'

// The synced note field predates bookmarks. Keep an existing freeform note at 0:00.
function decode(text: string): PodcastMark[] {
  if (!text) return []
  if (!text.startsWith(prefix)) return [{ id: 'original', at: 0, note: text }]
  const rows = JSON.parse(text.slice(prefix.length))
  if (!Array.isArray(rows) || !rows.every(m => typeof m?.id === 'string' && typeof m.note === 'string' && Number.isFinite(m.at) && m.at >= 0)
    || new Set(rows.map(m => m.id)).size !== rows.length) throw new Error('Unable to read the bookmarks. The existing note was left unchanged.')
  return rows
}

export async function podcastMarks(episode: string, show?: string) {
  const find = (items: Item[]) => items.find(i => i.episode.id === episode)
  if (show) {
    const item = find(await call<Item[]>('podcasts', 'episodes', { id: show }))
    if (item) return decode(item.note)
  } else {
    const saved = find(await call<Item[]>('podcasts', 'downloads'))
    if (saved) return decode(saved.note)
    // Restored playback only supplies an episode ID. Older add-ons index notes by feed.
    for (const { id } of await call<{ id: string }[]>('podcasts', 'list')) {
      const item = find(await call<Item[]>('podcasts', 'episodes', { id }))
      if (item) return decode(item.note)
    }
  }
  throw new Error('This episode is no longer available in Podcasts.')
}

export async function savePodcastMark(episode: string, show: string | undefined, at: number, note: string, original?: PodcastMark) {
  const marks = await podcastMarks(episode, show)
  if (original) {
    const mark = marks.find(m => m.id === original.id)
    if (!mark || mark.note !== original.note || mark.at !== original.at) throw new Error('This bookmark changed. Reopen Notes to see the latest version.')
    mark.note = note
  } else {
    marks.push({ id: crypto.randomUUID(), at, note })
  }
  const text = prefix + JSON.stringify(marks.sort((a, b) => a.at - b.at))
  if (new TextEncoder().encode(text).length > 4096) throw new Error('Notes for one episode can use up to 4 KB. Shorten the comment or edit another bookmark.')
  await call('podcasts', 'set_note', { episode, note: text })
}
