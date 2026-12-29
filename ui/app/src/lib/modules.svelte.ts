// Which modules and add-ons this install has, from Core's core.modules (issue #21, PR #25).
// Music and Library are always there. Cast, Remote and DJ come with the Server or Full edition and
// can't be removed. Podcasts, Lab, Downloader and the rest are add-ons the user installed later.
// Older servers without core.modules: fall back to guessing from core.manifest engine ids.
import type { ModuleInfo, LibraryAction } from '@amp/api/types'
import { call, listen } from './engine'

export type ModuleId = 'dj' | 'cast' | 'remote'
export type AddonId = 'podcasts' | 'bookshelf' | 'lab' | 'downloader'
const MODULES: ModuleId[] = ['dj', 'cast', 'remote']
const ADDONS: AddonId[] = ['podcasts', 'bookshelf', 'lab', 'downloader']
export function hasModuleScreen(id: string): id is ModuleId {
  return (MODULES as string[]).includes(id)
}
export function hasScreen(id: string): id is ModuleId | AddonId {
  return hasModuleScreen(id) || (ADDONS as string[]).includes(id)
}
export function addonHref(id: string) {
  return hasScreen(id) ? '#/' + id : '#/addon/' + encodeURIComponent(id)
}
const usable = (state: string) => state !== 'failed' && state !== 'removed'

class Installed {
  list: ModuleInfo[] = $state([])
  engines: Set<string> = $state(new Set())
  libraryActions: LibraryAction[] = $state([])
  private actionVersion = 0
  private async refreshActions() {
    const version = ++this.actionVersion
    const actions = await call<LibraryAction[]>('addons', 'library_actions').catch(() => [])
    if (version === this.actionVersion) this.libraryActions = Array.isArray(actions) ? actions : []
  }
  loaded = $state(false)
  serverEditor = $state(false)

  editorError = $state('')
  async setEditor(enabled: boolean) {
    try {
      this.serverEditor = await call<boolean>('server','lab_editor',{enabled})
      this.editorError = ''
    } catch (e) { this.editorError = (e as Error).message }
  }
  private started = false
  /** Edition modules beyond Music and Library, in Core's menu order. */
  modules = $derived(this.list.filter(m => ((m.kind === 'built_in' && m.menu.group === 'main') || m.kind === 'addon') && hasModuleScreen(m.id) && usable(m.state)).map(m => m.id as ModuleId))
  /** Add-ons with a screen in this app, in Core's menu order. */
  addons = $derived(this.list.filter(m => m.kind === 'addon' && (ADDONS as string[]).includes(m.id) && usable(m.state)).map(m => m.id as AddonId))
  /** Installed add-ons this app has no screen for yet (third-party packages). */
  others = $derived(this.list.filter(m => m.kind === 'addon' && !hasScreen(m.id) && usable(m.state)))
  edition = $derived(this.list[0]?.edition ?? null)
  editorVisible = $derived(this.edition === 'server' ? this.serverEditor : this.loaded)
  canManageAddons = $derived(this.engines.has('addons'))

  has(module: string) { return this.list.some(m => m.id === module && usable(m.state)) }

  start() {
    if (this.started) return
    this.started = true
    void this.refresh()
    listen(['core.engines'], () => void this.refresh())
    listen(['addons.changed', 'addons.unavailable'], () => void this.refreshActions())
  }
  async refresh() {
    try {
      const manifest = await call<{ id: string, state?: string, module?: string | null }[]>('core', 'manifest')
      this.engines = new Set(manifest.filter(e => usable(e.state ?? 'running')).map(e => e.id))
      if (this.engines.has('addons')) void this.refreshActions()
      else { this.actionVersion++; this.libraryActions = [] }
      try { this.list = await call<ModuleInfo[]>('core', 'modules') }
      catch { this.list = guess(manifest) }
    } catch { /* keep what we had */ }
    if (this.edition === 'server' && this.has('lab')) {
      try { this.serverEditor = await call<boolean>('server','lab_editor') }
      catch { this.serverEditor = false }
    }
    this.loaded = true
  }
}

// Pre-#25 servers: one entry per known engine id.
function guess(manifest: { id: string, state?: string }[]): ModuleInfo[] {
  const ids = new Set(manifest.map(e => e.id))
  const entry = (id: string, kind: 'built_in' | 'addon', order: number): ModuleInfo => ({
    edition: 'full', id, name: id, title: id.toUpperCase(), kind, state: 'running', engines: [id],
    menu: { group: kind === 'addon' ? 'addons' : 'main', order }, contributions_in: [],
  })
  return [
    ...MODULES.filter(m => ids.has(m)).map((m, i) => entry(m, 'built_in', 2 + i)),
    ...ADDONS.filter(a => ids.has(a)).map(a => entry(a, 'addon', 100)),
  ]
}

export const installed = new Installed()
