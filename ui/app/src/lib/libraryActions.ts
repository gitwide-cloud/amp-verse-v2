import type { MenuItem } from '@amp/kit'
import { call } from './engine'
import { installed } from './modules.svelte'

// Native list providers retain the screen's warm-up, navigation and permission checks.
export const nativeListActions = [
  { id: 'dj', label: 'Send to DJ' },
  { id: 'ai', label: 'Send to DJ AI' },
  { id: 'lab', label: 'Send to Lab' },
] as const

type Target =
  | { song_id: string }
  | { song_ids: string[] }
  | { playlist_id: string, source_type: 'playlist' | 'smart' | 'crate', as_profile?: string }

export interface Selection {
  target: Target
  say: (message: string) => void
  busy?: boolean
}

export type LibraryItem = MenuItem & { key?: string }

// Group only the commands actually offered by this installation and profile.
export function groupFrom(items: LibraryItem[], start: number, key: string, label: string) {
  if (items.length - start < 2) return
  const children = items.splice(start)
  const divider = children[0].divider
  if (divider) children[0] = { ...children[0], divider: false }
  items.push({ key, label, children, divider, disabled: children.every(child => child.disabled) })
}

// Native actions keep their navigation and permission checks. Packages can add
// commands but cannot replace a native action or receive paths or media bytes.
export function libraryMenu(native: LibraryItem[], selection?: Selection) {
  if (!selection) return native
  const { target, say } = selection
  const type = 'song_id' in target ? 'song' : 'song_ids' in target ? 'songs' : 'playlist'
  const items = [...native]
  if ('song_id' in target && (installed.engines.has('dj') || installed.has('dj'))) {
    const start = items.length
    for (const deck of ['a', 'b']) {
      const letter = deck.toUpperCase()
      items.push({
        key: 'dj:' + deck, label: 'Load on DJ deck ' + letter, divider: deck === 'a', disabled: selection.busy,
        onselect: async () => {
          try {
            await call('dj', 'load', { deck, song: target.song_id })
            say('Loaded on deck ' + letter)
          } catch (e) { say((e as Error).message) }
        },
      })
    }
    groupFrom(items, start, 'decks', 'Load on DJ deck')
  }
  if (!installed.libraryActions.length) return items
  const normalize = (s: string) => s.trim().toLowerCase().replace(/(…|\.\.\.)$/, '')
  const labels = new Set(items.flatMap(i => [i, ...(i.children ?? [])]).map(i => normalize(i.label)))
  if (type === 'songs') {
    for (const label of ['Add to playlist', 'Skip', "Don't skip", 'Keep on this device', 'Send to server', 'Analyse']) labels.add(normalize(label))
  }
  for (const item of nativeListActions) labels.add(normalize(item.label))
  labels.add(normalize('Add-ons'))
  const start = items.length
  const methods = new Set<string>()
  for (const action of installed.libraryActions) {
    const { engine, method, label, applies_to, id } = action
    const key = engine + ':' + method
    if (applies_to !== type || labels.has(normalize(label)) || methods.has(key)) continue
    labels.add(normalize(label))
    methods.add(key)
    items.push({
      key: 'addon:' + engine + ':' + id, label, hint: engine,
      divider: methods.size === 1 && !!items.length, disabled: selection.busy,
      onselect: async () => {
        if (!installed.libraryActions.some(a => a.engine === engine && a.method === method && a.id === id && a.applies_to === type)) {
          say('This add-on is no longer available.')
          return
        }
        try {
          await call(engine, method, target)
          say(label + ' completed.')
        } catch (e) { say((e as Error).message || label + ' failed.') }
      },
    })
  }
  groupFrom(items, start, 'addons', 'Add-ons')
  return items
}
