import { test, expect } from '@playwright/test'

test('Analysis opens the library with per-song status and pages on demand', async ({ page }) => {
  const jobs: string[] = []
  const offsets: number[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.engine === 'library' && r.method === 'songs') {
        const { offset, limit } = r.params
        offsets.push(offset)
        return reply({ total: 51, songs: Array.from({ length: Math.min(limit, 51 - offset) }, (_, i) => ({
          id: String(i + offset), title: 'Track ' + (i + offset), analysis: ['waiting', 'running', 'done', 'failed'][i] ?? 'waiting',
        })) })
      }
      if (r.engine === 'library' && r.method === 'spoken_review') return reply({ total: 0 })
      if (r.engine === 'library' && r.method === 'organize_status') return reply({
        auto_sorted: 0, stats: { analysed: 1, waiting: 48 },
        sort: jobs.length ? { kind: 'music', done: 1, total: 1, skipped: 0, failed: 0, state: 'done' } : null,
      })
      if (r.engine === 'library' && r.method === 'organize_plan') {
        expect(r.params.scope).toBe('analysed')
        return reply({ job: 'preview', moves: 1, unchanged: 0, skipped: 0, conflicts: 0, unknown_tags: 0,
          examples: [{ from: 'old.wav', to: 'Track 2.wav' }] })
      }
      if (r.engine === 'library' && r.method === 'organize_run') {
        jobs.push(r.params.job)
        return reply({ job: r.params.job })
      }
      if (r.engine === 'library' && r.method === 'stats') return reply({ waiting: 48, analysed: 1 })
      if (r.engine === 'genius' && r.method === 'queue') return reply([{ id: '0', stage: 'quick' }, { id: '1', stage: 'deep' }])
      if (r.engine === 'genius') return reply({})
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/library/analysis')
  const list = page.getByRole('list', { name: 'Song analysis status' })
  for (const state of ['Queued', 'Running', 'Done', 'Failed', 'Waiting']) await expect(list).toContainText(state)
  await expect(list.getByRole('link', { name: 'Edit Track 2', exact: true })).toHaveAttribute('href', '#/library/songs/edit/2')
  await page.getByText('Sort analysed music and fix filenames').click()
  const preview = page.getByRole('button', { name: 'Preview changes' })
  await preview.click()
  await expect(page.getByText('old.wav')).toBeVisible()
  await page.getByLabel('File naming pattern').fill('Clean {title}')
  const apply = page.getByRole('button', { name: /Apply 1 file/ })
  await expect(apply).toHaveCount(0)
  expect(jobs).toEqual([])
  await preview.click()
  await apply.click()
  await expect(page.getByText(/1 of 1 processed/)).toBeVisible()
  expect(jobs).toEqual(['preview'])
  expect(offsets).not.toContain(50)
  await page.locator('section').filter({ has: list }).getByRole('button', { name: 'Next', exact: true }).click()
  await expect(list).toContainText('Track 50')
})

test('Genius separates preview, apply and undo for selected local rows', async ({ page }) => {
  let job: string | null = null
  let legacy = true
  const requests: unknown[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.engine === 'genius') return reply(r.method === 'queue' ? [] : {})
      if (r.engine !== 'library') return server.send(m)
      switch (r.method) {
        case 'stats': return reply({ waiting: 0, analysed: 2, songs: 2 })
        case 'songs': return reply({ total: 2, songs: [
          { id: 'one', title: 'First', path: 'music/one.mp3', analysis: 'done' },
          { id: 'server:two', title: 'Remote', analysis: 'done' },
        ] })
        case 'organize_status': return reply({ sort: null, bulk_job: r.params.include_bulk ? job : null })
        case 'organize_plan':
          expect(r.params).toEqual({ kind: 'music', scope: 'ids', ids: ['one'], edit: { genre: 'Electronic' } })
          return reply({ job: 'checked', bulk_edit: !legacy, moves: 1, conflicts: 0, unchanged: 0, skipped: 0,
            examples: [{ from: 'music/one.mp3', to: 'music/one.mp3', tag_changes: [{ field: 'genre', from: 'Pop', to: 'Electronic' }] }] })
        case 'organize_run':
          requests.push(r.params)
          job = r.params.job
          return reply({ job })
        case 'organize_undo':
          requests.push(r.params)
          job = null
          return reply({ undone: 1 })
        default: server.send(m)
      }
    })
    server.onMessage(m => ws.send(m))
  })
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('http://127.0.0.1:18790/#/library/analysis')
  await page.getByRole('checkbox', { name: 'Select visible files' }).check()
  await expect(page.getByRole('checkbox', { name: 'Select Remote' })).toBeDisabled()
  await page.getByRole('textbox', { name: 'Genre' }).fill('Electronic')
  const preview = page.getByRole('button', { name: 'Preview selected changes' })
  await preview.click()
  await expect(page.getByText(/could not preview every change/)).toBeVisible()
  legacy = false
  await preview.click()
  await expect(page.getByRole('dialog')).toContainText('Pop → Electronic')
  expect(requests).toEqual([])
  await page.getByRole('button', { name: 'Apply changes' }).click()
  await page.getByRole('button', { name: 'Undo last batch' }).click()
  await expect(page.getByText(/Undid changes to/)).toBeVisible()
  expect(requests).toEqual([{ job: 'checked' }, { job: 'checked' }])
})
