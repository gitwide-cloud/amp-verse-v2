// "Analyse waiting songs": the Genius engine takes song ids, not a scope, so collect every song that
// is waiting (or failed) page by page and send them in batches. Used by Analysis, the scan card,
// library setup and first-run setup.
import { call } from './engine'

export async function waitingIds(): Promise<string[]> {
  const ids: string[] = []
  for (let offset = 0; ; offset += 1000) {
    const page = await call<{ songs: { id: string, analysis: string }[], total: number }>('library', 'songs', { offset, limit: 1000 })
    for (const s of page.songs) if (s.analysis === 'waiting' || s.analysis === 'failed') ids.push(s.id)
    if (page.songs.length < 1000 || offset + 1000 >= page.total) break
  }
  return ids
}

/** Queues every waiting song; returns how many. */
export async function analyseWaiting(): Promise<number> {
  const ids = await waitingIds()
  for (let i = 0; i < ids.length; i += 2000) await call('genius', 'analyze', { ids: ids.slice(i, i + 2000), priority: 'normal' })
  return ids.length
}
