import { libraryMenu, nativeListActions, type Selection } from './libraryActions'
import type { MenuItem } from '@amp/kit'

type Kind = 'playlist' | 'smart' | 'crate'
type Action = 'play' | 'offline' | 'pin' | 'dj' | 'ai' | 'lab' | 'partner' | 'visibility' | 'station' | 'sources' | 'reset' | 'settings' | 'update' | 'rules' | 'rename' | 'remove' | 'copy'
type Handlers = Partial<Record<Action, () => void>>

export function listMenu(kind: Kind, handlers: Handlers, state: { busy: boolean, playable?: boolean, pinned?: boolean, generated?: boolean }, selection?: Selection) {
  const items: (MenuItem & { key: Action, onselect: () => void })[] = []
  function add(key: Action, label: string, extra: MenuItemExtras = {}) {
    const onselect = handlers[key]
    if (onselect) items.push({ key, label, onselect, ...extra, disabled: state.busy || extra.disabled })
  }
  add('play', 'Play', { disabled: state.playable === false })
  add('offline', 'Save offline', { hint: 'Original quality for offline listening' })
  add('pin', state.pinned ? 'Stop keeping DJ analysis offline' : 'Keep DJ analysis offline', { hint: 'Analysis only. Audio downloads are separate.' })
  for (const { id, label } of nativeListActions) add(id, label)
  add('partner', 'Send to Partner…')
  add('copy', 'Copy')
  add('visibility', 'Visibility…')
  if (kind !== 'smart') add('station', 'Make station')
  if (kind !== 'playlist') add('sources', 'Sources…', { divider: true })
  if (kind === 'crate') {
    add('update', state.generated ? 'Update' : 'Generate')
    add('reset', 'Reset plays')
    add('settings', 'Crate settings…')
  }
  if (kind === 'smart') {
    add('update', 'Update from sources')
    add('rules', 'Edit rules…')
  }
  add('rename', 'Rename…', { divider: true })
  add('remove', 'Delete ' + (kind === 'smart' ? 'station' : kind) + '…', { danger: true })
  return libraryMenu(items, selection && { ...selection, busy: state.busy })
}

type MenuItemExtras = Omit<MenuItem, 'label' | 'onselect'>
