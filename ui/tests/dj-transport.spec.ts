import { expect, test } from '@playwright/test'

test('a restarted DJ service replaces the frozen playing deck without auto-play', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 830 })
  const empty = { song: null, playing: false, seconds: 0, duration: 0, rate: 1, eq: [0, 0, 0], fader: 1, level: 0, stem_gains: [] }
  const idle = { a: empty, b: empty, side: [], loops: [0, 0], manual: false, crossfader: 0 }
  const live = { ...idle, a: { ...empty, song: 'one', playing: true, seconds: 93, duration: 180, bpm: 120 } }
  let running = true
  let restarted = false
  let service!: (id: string, state: string) => void
  let delayedReply: (() => void) | undefined
  const commands: string[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    let seq = 0
    service = (id, state) => ws.send(JSON.stringify({
      kind: 'announcement', engine: 'core', topic: 'core.engines', data: { id, state }, seq: ++seq,
    }))
    ws.onMessage(message => {
      const r = JSON.parse(String(message))
      if (r.kind !== 'request') return
      const key = r.engine + '.' + r.method
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (['dj.play', 'dj.ai.start', 'dj.pause', 'dj.set_crossfader'].includes(key)) commands.push(key)
      if (key === 'dj.state' && !running) {
        delayedReply = () => reply(live)
        return
      }
      reply(key === 'core.modules' ? [{ id: 'dj', edition: 'full', kind: 'addon', state: running ? 'running' : 'stopped', engines: ['dj', 'dj.ai'] }]
        : key === 'dj.state' ? (restarted ? idle : live)
        : key === 'dj.ai.plan' ? { running: !restarted, current: restarted ? null : 'one', next: [] }
        : key === 'library.song' ? { id: 'one', title: 'Test track', tags: {}, cues: [], preparation: { cue_in: 0 } } : [])
    })
  })
  await page.goto('http://127.0.0.1:18790/#/dj')
  const pause = page.getByRole('button', { name: 'Pause deck A' })
  await expect(pause).toBeVisible()
  await expect(page.locator('[data-deck="a"] .left')).toHaveText('−1:27')
  running = false
  service('dj.ai', 'stopped')
  service('dj', 'stopped')
  await expect(page.getByText(/The DJ service stopped/)).toBeVisible()
  await expect(pause).toHaveCount(0)
  await page.getByRole('button', { name: 'Try again', exact: true }).click()
  await expect.poll(() => !!delayedReply).toBe(true)
  restarted = running = true
  service('dj', 'running')
  service('dj.ai', 'running')
  // The replacement is idle. It does not send dj.decks or dj.ai.plan announcements.
  await expect(page.locator('[data-deck="a"] .where')).toHaveText('EMPTY')
  delayedReply!()
  await page.getByRole('navigation', { name: 'Swipe pages' }).getByRole('button', { name: 'Deck A' }).click()
  await expect(page.getByRole('button', { name: 'Play deck A' })).toBeDisabled()
  await expect(pause).toHaveCount(0)
  expect(commands).toEqual([])
})

test('DJ decks keep transport, reference tempo and planned timing separate', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 830 })
  const deck = { playing: false, reconnecting: false, buffering: false, seconds: 0, duration: 180, rate: 1, eq: [0, 0, 0], fader: 1, level: 0, stem_gains: [1, 1] }
  const state = {
    a: { ...deck, song: 'one', playing: true, seconds: 40, bpm: 120, level: 0.6 },
    b: { ...deck, song: 'two', bpm: 150 },
    side: [], loops: [0, 0], manual: false, crossfader: -1, transitioning: false, scheduled: true,
  }
  const plan = { running: true, current: 'one', next: [{ song: 'two', deck: 'b', at_seconds: 50, duration: 5 }] }
  const plays: string[] = []
  const pauses: string[] = []
  let publish!: () => void
  await page.routeWebSocket(/\/api$/, ws => {
    let seq = 0
    publish = () => {
      for (const [topic, data] of [['dj.decks', state], ['dj.ai.plan', plan]] as const) {
        ws.send(JSON.stringify({ kind: 'announcement', engine: topic === 'dj.decks' ? 'dj' : 'dj.ai', topic, data, seq: ++seq }))
      }
    }
    ws.onMessage(message => {
      const r = JSON.parse(String(message))
      if (r.kind !== 'request') return
      const key = r.engine + '.' + r.method
      if (key === 'dj.play') plays.push(r.params.deck)
      if (key === 'dj.pause') pauses.push(r.params.deck)
      const ok = key === 'core.modules' ? [{ id: 'dj', edition: 'full', kind: 'engine', state: 'running', engines: ['dj', 'dj.ai'] }]
        : key === 'dj.state' ? state : key === 'dj.ai.plan' ? plan
        : key === 'library.song' ? { id: r.params.id, title: r.params.id, tags: {}, cues: [], preparation: { cue_in: 8 } } : []
      ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
    })
  })
  await page.goto('http://127.0.0.1:18790/#/dj')
  const label = (deck: string) => page.locator(`[data-deck="${deck}"] .where`)
  const level = (deck: string) => page.getByRole('meter', { name: `Deck ${deck} mix level` })
  await expect(label('b')).toHaveText('CUED')
  await expect(page.getByText('B · CUED')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Play deck B' })).toBeVisible()
  await expect(level('A')).toHaveAttribute('aria-valuenow', '60')
  state.a.reconnecting = true
  publish()
  const retry = page.getByText('Deck A · Reconnecting to the music server…')
  await expect(retry).toBeVisible()
  await expect(level('A')).toHaveAttribute('aria-valuenow', '60')
  state.a.buffering = true
  publish()
  await expect(label('a')).toHaveText('BUFFERING')
  await expect(level('A')).toHaveAttribute('aria-valuenow', '0')
  await expect(page.getByRole('button', { name: 'Pause deck A' })).toBeVisible()
  await expect(page.locator('[data-deck="a"] .ring.playing')).toHaveCount(0)
  state.a.reconnecting = state.a.buffering = false
  publish()
  await expect(retry).toHaveCount(0)
  await expect(page.locator('[data-deck="a"] .ring.playing')).toHaveCount(1)
  expect(plays).toEqual([])
  Object.assign(state.b, { playing: true, seconds: 12, level: 0.75 })
  state.transitioning = true
  state.crossfader = 0.85
  publish()
  await expect(page.getByText('150.0 BPM')).toBeVisible()
  await expect(page.getByRole('button', { name: /Pause deck [AB]/ })).toHaveCount(2)
  await expect(level('A')).toHaveAttribute('aria-valuenow', '7')
  await expect(level('B')).toHaveAttribute('aria-valuenow', '74')
  await expect(page.getByRole('slider', { name: 'Crossfader' })).toHaveAttribute('aria-valuenow', '0.85')
  await expect(page.locator('[aria-label="Deck A position"] .zone')).toHaveCount(1)
  Object.assign(state.a, { playing: false, seconds: 0 })
  state.transitioning = false
  state.crossfader = 1
  publish()
  await expect(page.locator('.overview .zone')).toHaveCount(0)
  plan.current = 'two'
  plan.next = [{ song: 'one', deck: 'a', at_seconds: 24, duration: 5 }]
  publish()
  await expect(label('a')).toHaveText('CUED')
  await expect(page.getByText('A · CUED')).toBeVisible()
  await expect(page.locator('[aria-label="Deck B position"] .zone')).toHaveCount(1)
  await expect(level('A')).toHaveAttribute('aria-valuenow', '0')
  await page.getByRole('button', { name: 'Pause deck B' }).click()
  await expect.poll(() => pauses).toEqual(['b'])
  state.b.playing = false
  publish()
  await expect(label('b')).toHaveText('PAUSED')
  await expect(page.getByRole('button', { name: /Pause deck [AB]/ })).toHaveCount(0)
  state.transitioning = true
  state.a.playing = state.b.playing = true
  state.crossfader = -0.85
  publish()
  await expect(page.getByText('120.0 BPM')).toBeVisible()
  await expect(page.locator('[aria-label="Deck B position"] .zone')).toHaveCount(1)
  await expect(level('A')).toHaveAttribute('aria-valuenow', '60')
  await expect(level('B')).toHaveAttribute('aria-valuenow', '9')
  state.transitioning = false
  state.a.playing = false
  state.manual = true
  state.crossfader = 0
  plan.running = false
  state.a.seconds = 30
  publish()
  await expect(label('a')).toHaveText('PAUSED')
  await page.getByRole('button', { name: 'Mix now' }).click()
  await expect.poll(() => plays).toEqual(['a'])
})
