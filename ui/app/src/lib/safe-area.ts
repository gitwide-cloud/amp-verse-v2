// The Android app draws under the status bar and the navigation bar. Browsers report their heights
// as env(safe-area-inset-top/bottom), but older Android WebViews report 0, which let the menu slide
// under the status bar and hid the player bar behind the navigation buttons.
//
// Android phones use either classic buttons (back / home / recents) or swipe gestures, and the app
// can't always tell which. So Settings → Look has a choice, saved on this device:
//   classic → 48 px at the bottom, gestures → 24 px (the swipe bar).
// Without a choice, the app guesses classic, the taller one, so nothing is hidden.
// The host can set exact values instead (#117); the user's choice still wins at the bottom.
import { inApp } from '@amp/api'

export type NavMode = 'classic' | 'gestures'
const KEY = 'amp.android.nav'
const TOP_PX = 32
const BOTTOM_PX: Record<NavMode, number> = { classic: 48, gestures: 24 }

export const isAndroidApp = () => inApp() && /Android/i.test(navigator.userAgent)

export function navMode(): NavMode {
  try { return localStorage.getItem(KEY) === 'gestures' ? 'gestures' : 'classic' } catch { return 'classic' }
}

export function setNavMode(mode: NavMode) {
  try { localStorage.setItem(KEY, mode) } catch { /* private mode: still applies until restart */ }
  document.documentElement.style.setProperty('--amp-user-safe-bottom', `${BOTTOM_PX[mode]}px`)
}

export function safeArea() {
  if (!isAndroidApp()) return
  const root = document.documentElement.style
  if (measure('top') < 1 && !root.getPropertyValue('--amp-host-safe-top')) root.setProperty('--amp-host-safe-top', `${TOP_PX}px`)
  root.setProperty('--amp-user-safe-bottom', `${BOTTOM_PX[navMode()]}px`)
}

function measure(side: 'top' | 'bottom') {
  const probe = document.createElement('div')
  probe.style.cssText = `position:fixed;top:0;height:env(safe-area-inset-${side},0px);visibility:hidden;pointer-events:none`
  document.body.append(probe)
  const h = probe.getBoundingClientRect().height
  probe.remove()
  return h
}
