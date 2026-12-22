// Applies the active skin to <html>: data-amp-skin (a built-in id, or the third-party skin's base),
// data-amp-mode (dark | light), and a <link> to the skin's sanitised theme.css. Issue #28.
// Until the skins engine exists, built-ins are saved with ui.set_theme, as Settings did before.
import { BUILT_IN, DEFAULT_SKIN } from '@amp/kit/skin-contract'
import { call, listen } from './engine'

export interface SkinInfo {
  id: string, name: string, author: string, version: string, kind: 'amp' | 'classic', built_in: boolean,
  description: string, preview_url?: string | null, supports?: { light: boolean, dark: boolean, phone: boolean, layouts: string[] }, active_on?: string[]
}
interface Active { id: string, kind: 'amp' | 'classic', base?: string, mode?: 'dark' | 'light', css_url?: string | null, asset_base?: string | null, layouts?: Record<string, string> }

export const SYSTEM = 'system'
const builtIn = (id: string) => BUILT_IN.find(s => s.id === id)
const LINK_ID = 'amp-skin-css'

class Skin {
  /** What the user picked: 'system', a built-in id, or an installed skin's id. */
  chosen = $state(SYSTEM)
  /** What's drawn now: a built-in id, or a third-party skin's id. */
  active: Active = $state({ id: DEFAULT_SKIN, kind: 'amp' })
  installed: SkinInfo[] = $state([])
  /** False until the skins engine (#28) answers; the screen then offers import and browse. */
  engine = $state(false)
  private started = false
  private media = typeof matchMedia === 'function' ? matchMedia('(prefers-color-scheme: light)') : null

  start() {
    if (this.started) return
    this.started = true
    this.media?.addEventListener('change', () => { if (this.chosen === SYSTEM) this.draw() })
    listen(['skins.changed', 'ui.theme'], () => void this.load())
    void this.load()
  }

  async load() {
    try {
      const [list, active] = await Promise.all([call<SkinInfo[]>('skins', 'list'), call<Active>('skins', 'active', {})])
      this.engine = true
      this.installed = list.filter(s => !s.built_in)
      this.chosen = active.id
      this.active = active
    } catch (e) {
      this.engine = false
      const saved = await call<{ name: string }>('ui', 'theme').catch(() => ({ name: SYSTEM }))
      this.chosen = saved.name === SYSTEM || builtIn(saved.name) ? saved.name : SYSTEM
      this.active = { id: this.chosen === SYSTEM ? this.systemPick() : this.chosen, kind: 'amp' }
    }
    this.draw()
  }

  async choose(id: string) {
    const before = { chosen: this.chosen, active: this.active }
    this.chosen = id
    if (builtIn(id) || id === SYSTEM) { this.active = { id: id === SYSTEM ? this.systemPick() : id, kind: 'amp' }; this.draw() }
    try {
      if (this.engine) await call('skins', 'apply', { id, device: 'this' })
      else await call('ui', 'set_theme', { name: id })
      if (this.engine) await this.load()
    } catch (e) {
      this.chosen = before.chosen; this.active = before.active; this.draw()
      throw e
    }
  }

  private systemPick() { return this.media?.matches ? 'light' : DEFAULT_SKIN }

  private draw() {
    if (typeof document === 'undefined') return
    const root = document.documentElement
    const id = this.chosen === SYSTEM ? this.systemPick() : this.active.id
    const own = builtIn(id)
    const base = own ? own.id : builtIn(this.active.base ?? '')?.id ?? DEFAULT_SKIN
    root.dataset.ampSkin = base
    root.dataset.ampMode = own?.mode ?? this.active.mode ?? builtIn(base)?.mode ?? 'dark'
    if (!own && this.active.id !== base) root.dataset.ampSkinId = this.active.id
    else delete root.dataset.ampSkinId
    let link = document.getElementById(LINK_ID) as HTMLLinkElement | null
    const css = own ? null : this.active.css_url ?? null
    if (!css) { link?.remove(); return }
    if (!link) { link = document.createElement('link'); link.id = LINK_ID; link.rel = 'stylesheet'; document.head.appendChild(link) }
    if (link.getAttribute('href') !== css) link.href = css
  }
}

export const skin = new Skin()
