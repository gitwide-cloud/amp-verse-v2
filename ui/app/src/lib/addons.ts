// Small helpers shared by the add-on manager's screen and dialogs.
import type { AddonInfo, AddonState } from '@amp/api/addons'

export const NOT_SANDBOXED = 'Add-ons aren\'t sandboxed. Once turned on, an add-on can do anything AMP Verse can do on this computer. Only turn on add-ons from people you trust.'

export function size(bytes: number) {
  if (!bytes) return ''
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`
  return `${(bytes / 1024 / 1024).toFixed(bytes < 10 * 1024 * 1024 ? 1 : 0)} MB`
}

export function stateText(a: AddonInfo): { text: string, tone: 'ok' | 'muted' | 'danger' | 'info' } {
  const s: AddonState = a.state
  if (s === 'unavailable') return { text: 'Couldn\'t start', tone: 'danger' }
  if (s === 'update_ready') return { text: 'Update ready', tone: 'info' }
  if (s === 'running') return { text: 'On', tone: 'ok' }
  return { text: a.enabled ? 'Starting…' : 'Off', tone: 'muted' }
}

export function trustText(a: { official: boolean, trust?: string, publisher?: { name: string } }) {
  if (a.official) return 'Official · made by AMP Verse'
  return `From ${a.publisher?.name || 'an unknown publisher'} · not reviewed by AMP Verse`
}

/** The engine's own explanation of what an add-on can do, else ours. */
export function warnText(a: { trust?: string }) { return a.trust || NOT_SANDBOXED }
