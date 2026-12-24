import { beforeEach, describe, expect, it, vi } from 'vitest'

vi.useFakeTimers({ shouldAdvanceTime: true })
const handlers: ((ev: { data: unknown }) => void)[] = []
vi.mock('./engine', () => ({
  listen: (_: string[], h: (ev: { data: unknown }) => void) => { handlers.push(h); return () => {} },
  call: vi.fn(async () => ({ job: 'j1' })),
}))
const { scans } = await import('./scans.svelte')
const emit = (data: unknown) => handlers.forEach(h => h({ data }))

describe('scan chip', () => {
  beforeEach(() => { scans.jobs = []; scans.finished = null })
  it('"Scan all" on a new engine does not leave an "All folders" scan running', async () => {
    await scans.rescan()
    expect(scans.running.map(j => j.folder)).toEqual([])
    emit({ folder: '/music', state: 'reading', files_done: 1, files_total: 4 })
    expect(scans.running.map(j => j.folder)).toEqual(['/music'])
    emit({ folder: '/music', state: 'done', added: 4 })
    expect(scans.running).toEqual([])
  })
  it('hides a scan the engine has gone quiet about', async () => {
    emit({ folder: '/nas', state: 'reading' })
    expect(scans.running.length).toBe(1)
    vi.advanceTimersByTime(3 * 60_000 + 20_000)
    expect(scans.running).toEqual([])
  })
})
