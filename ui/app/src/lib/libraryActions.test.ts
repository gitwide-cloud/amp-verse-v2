import { beforeEach, expect, it, vi } from 'vitest'
import { installed } from './modules.svelte'
import { call } from './engine'
import { listMenu } from './listMenu'
import { libraryMenu } from './libraryActions'

vi.mock('./engine', () => ({ call: vi.fn() }))
vi.mock('./modules.svelte', () => ({ installed: { engines: new Set(['dj']), libraryActions: [] } }))

beforeEach(() => {
  installed.libraryActions = []
  vi.clearAllMocks()
})

it('groups only offered actions and keeps destructive actions separate', () => {
  const ai = vi.fn()
  const handlers = { ai, dj: vi.fn(), sources: vi.fn(), rules: vi.fn(), remove: vi.fn() }
  const menu = listMenu('smart', handlers, { busy: false })
  expect(menu.map(a => a.key)).toEqual(['send', 'manage', 'remove'])
  expect(menu[1].children?.map(c => c.label)).toEqual(['Sources…', 'Edit rules…'])
  expect(menu[2].danger).toBe(true)
  menu[0].children?.[1].onselect?.()
  expect(ai).toHaveBeenCalledOnce()
  expect(listMenu('playlist', { ai }, { busy: false })[0].key).toBe('ai')
  expect(listMenu('crate', handlers, { busy: true }).every(a => a.disabled)).toBe(true)
})

it('keeps the DJ deck command tied to the selected song', async () => {
  const menu = libraryMenu([], { target: { song_id: 'track' }, say: vi.fn() })
  expect(menu.map(a => a.key)).toEqual(['decks'])
  await menu[0].children?.[1].onselect?.()
  expect(call).toHaveBeenCalledWith('dj', 'load', { deck: 'b', song: 'track' })
})

it('deduplicates child labels and rejects a removed add-on even inside a group', async () => {
  const selection = { target: { song_id: 'track' }, say: vi.fn() }
  installed.libraryActions = ['Load on DJ deck B', 'Export', 'Inspect'].map(label => ({
    id: label, engine: 'community.demo.tools', applies_to: 'song', method: label, label,
  }))
  const actions = libraryMenu([], selection)[1]
  expect(actions.children?.map(c => c.label)).toEqual(['Export', 'Inspect'])
  installed.libraryActions = []
  await actions.children?.[0].onselect?.()
  expect(call).not.toHaveBeenCalled()
  expect(selection.say).toHaveBeenCalledWith('This add-on is no longer available.')
})
