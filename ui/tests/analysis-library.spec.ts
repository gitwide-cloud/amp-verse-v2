import { test, expect } from '@playwright/test'

test('Analysis opens the library with per-song status and pages on demand', async ({ page }) => {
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
  expect(offsets).not.toContain(50)
  await page.locator('section').filter({ has: list }).getByRole('button', { name: 'Next', exact: true }).click()
  await expect(list).toContainText('Track 50')
})
