// The Android app draws under the status bar and the navigation bar (back / home / recents).
// Browsers report their heights as env(safe-area-inset-top/bottom), but older Android WebViews
// report 0, which let the menu slide under the status bar and hid the player bar behind the
// navigation buttons. In the Android app, if the WebView reports nothing, leave room for a typical
// status bar and a three-button navigation bar. The host can set the exact values instead (#117).
import { inApp } from '@amp/api'

const FALLBACK_PX = 32
const FALLBACK_BOTTOM_PX = 48

export function safeArea() {
  if (!inApp() || !/Android/i.test(navigator.userAgent)) return
  const root = document.documentElement.style
  if (measure('top') < 1 && !root.getPropertyValue('--amp-host-safe-top')) root.setProperty('--amp-host-safe-top', `${FALLBACK_PX}px`)
  if (measure('bottom') < 1 && !root.getPropertyValue('--amp-host-safe-bottom')) root.setProperty('--amp-host-safe-bottom', `${FALLBACK_BOTTOM_PX}px`)
}

function measure(side: 'top' | 'bottom') {
  const probe = document.createElement('div')
  probe.style.cssText = `position:fixed;top:0;height:env(safe-area-inset-${side},0px);visibility:hidden;pointer-events:none`
  document.body.append(probe)
  const h = probe.getBoundingClientRect().height
  probe.remove()
  return h
}
