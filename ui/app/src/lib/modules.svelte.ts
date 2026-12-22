// Which modules and add-ons this install has, read from Core's engine list.
// Player and Library are always there. Podcasts, Lab and Downloader are add-ons with their own screens.
// Cast, Remote and DJ come with the Server or Full edition
// and can't be removed. Lab, Downloader and the rest are add-ons the user installed later.
// When Core gains core.modules (issue #21), read that instead of guessing from engine ids.
import { call, listen } from './engine'

export type ModuleId = 'dj' | 'cast' | 'remote'
export type AddonId = 'podcasts' | 'lab' | 'downloader'
const MODULES: ModuleId[] = ['dj', 'cast', 'remote']
const ADDONS: AddonId[] = ['podcasts', 'lab', 'downloader']

class Installed {
  engines: Set<string> = $state(new Set())
  loaded = $state(false)
  private started = false
  modules = $derived(MODULES.filter(m => this.engines.has(m)))
  addons = $derived(ADDONS.filter(a => this.engines.has(a)))
  canManageAddons = $derived(this.engines.has('addons'))

  start() {
    if (this.started) return
    this.started = true
    void this.refresh()
    listen(['core.engines'], () => void this.refresh())
  }
  async refresh() {
    try {
      const list = await call<{ id: string, state?: string }[]>('core', 'manifest')
      this.engines = new Set(list.filter(e => e.state !== 'failed').map(e => e.id))
    } catch { /* keep what we had */ }
    this.loaded = true
  }
}

export const installed = new Installed()
