// Applies the active skin to <html>: data-amp-skin (a built-in id, or the third-party skin's base),
// data-amp-mode (dark | light), and a <link> to the skin's sanitised theme.css. Issue #28.
// Until the skins engine exists, built-ins are saved with ui.set_theme, as Settings did before.
import { BUILT_IN, DEFAULT_SKIN, TOKENS } from '@amp/kit/skin-contract'
import { declaredIn, deriveTokens, serverSafe } from '@amp/kit/derive'
import skinsCss from '@amp/kit/skins.css?raw'
import { call, listen } from './engine'

export interface SkinInfo {
  id: string, name: string, author: string, version: string, kind: 'amp' | 'classic', built_in: boolean,
  description: string, preview_url?: string | null, supports?: { light: boolean, dark: boolean, phone: boolean, layouts: string[] }, active_on?: string[]
}
interface Active { id: string, kind: 'amp' | 'classic', base?: string, mode?: 'dark' | 'light', css_text?: string | null, css_url?: string | null, asset_base?: string | null, layouts?: Record<string, string>, addons?: Record<string, string> }

export const SYSTEM = 'system'
const builtIn = (id: string) => BUILT_IN.find(s => s.id === id)
const LINK_ID = 'amp-skin-css'
const DERIVED_ID = 'amp-skin-derived'

/** Tokens a built-in skin sets itself: its own block in skins.css. modern-black is tokens.css, which sets them all. */
function builtInDeclares(id: string): Set<string> | null {
  if (id === DEFAULT_SKIN) return null
  const start = skinsCss.indexOf(`:root[data-amp-skin='${id}']`)
  if (start < 0) return new Set()
  return declaredIn(skinsCss.slice(start, skinsCss.indexOf('}', start)))
}

class Skin {
  /** What the user picked: 'system', a built-in id, or an installed skin's id. */
  chosen = $state(SYSTEM)
  /** What's drawn now: a built-in id, or a third-party skin's id. */
  active: Active = $state({ id: DEFAULT_SKIN, kind: 'amp' })
  installed: SkinInfo[] = $state([])
  /** Every contract token's value right now, after the skin and the filled-in colours. Add-on screens get this. */
  resolved: Record<string, string> = $state({})
  /** False until the skins engine (#28) answers; the screen then offers import and browse. */
  engine = $state(false)
  private imported?: CSSStyleSheet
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
      const [list, active] = await Promise.all([call<SkinInfo[]>('skins', 'list'), call<Active | null>('skins', 'active', {})])
      this.engine = true
      this.installed = list.filter(s => !s.built_in)
      if (active) {
        this.chosen = active.id
        this.active = active
        this.draw()
        return
      }
    } catch {
      this.engine = false
    }
    {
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
    if (this.imported) {
      document.adoptedStyleSheets = document.adoptedStyleSheets.filter(sheet => sheet !== this.imported)
      this.imported = undefined
    }
    if (!own && this.active.css_text) {
      link?.remove()
      this.imported = new CSSStyleSheet()
      this.imported.replaceSync(this.active.css_text)
      document.adoptedStyleSheets = [...document.adoptedStyleSheets, this.imported]
      this.fillIn(declaredIn(this.active.css_text))
      return
    }
    const css = own ? null : this.active.css_url ?? null
    if (!css) { link?.remove(); this.fillIn(builtInDeclares(base) ?? new Set(TOKENS.map(t => t.name))); return }
    if (!link) { link = document.createElement('link'); link.id = LINK_ID; link.rel = 'stylesheet'; document.head.appendChild(link) }
    if (link.getAttribute('href') !== css) {
      link.href = css
      link.onload = () => void fetch(css).then(r => r.text()).then(text => this.fillIn(declaredIn(text))).catch(() => this.fillIn(new Set()))
    }
  }

  /** Works out the colours the skin didn't set (deck colours, text on coloured fills) from the ones it did. */
  fillIn(declared: Set<string>) {
    document.getElementById(DERIVED_ID)?.remove()
    const style = getComputedStyle(document.documentElement)
    const values = deriveTokens(n => style.getPropertyValue(n), declared)
    const body = Object.entries(values).map(([k, v]) => `${k}: ${v};`).join(' ')
    if (body) {
      const el = document.createElement('style')
      el.id = DERIVED_ID
      el.textContent = `:root { ${body} }`
      document.head.appendChild(el)
    }
    this.share()
  }

  /** The resolved colours as a stylesheet, for pages outside this document (add-on screens, guest page, OBS). */
  cssText() { return `:root { ${Object.entries(this.resolved).map(([k, v]) => `${k}: ${v};`).join(' ')} }` }

  /**
   * Hands the resolved skin to everything that draws outside this document, so add-on screens match it:
   * each add-on screen frame gets a postMessage, and the skins engine keeps a copy for pages the
   * server renders (issue #17 web screens, #28 /_amp/skin.css).
   */
  private share() {
    const style = getComputedStyle(document.documentElement)
    this.resolved = Object.fromEntries(TOKENS.map(t => [t.name, style.getPropertyValue(t.name).trim()]).filter(([, v]) => v))
    for (const frame of document.querySelectorAll<HTMLIFrameElement>('iframe[data-amp-addon-screen]')) {
      const origin = frame.dataset.ampAddonOrigin
      if (origin) this.sendTo(frame, origin)
    }
    if (this.engine) void call('skins', 'set_resolved', { device: 'this', mode: document.documentElement.dataset.ampMode, tokens: serverSafe(this.resolved) }).catch(() => {})
  }
  /** Sends the current skin to one add-on screen frame when it finishes loading. */
  // Colours go to every add-on screen. Layout (moving, resizing) goes only when the skin has a file
  // for that add-on: layout_url points at the skin's sanitised addons/<id>.css.
  sendTo(frame: HTMLIFrameElement, origin: string) {
    const addon = frame.dataset.ampAddonId ?? ''
    frame.contentWindow?.postMessage({
      type: 'amp:skin', skin: this.active.id, mode: document.documentElement.dataset.ampMode,
      tokens: this.resolved, css: this.cssText(), layout_url: this.active.addons?.[addon] ?? null,
    }, origin)
  }
}

export const skin = new Skin()
