// The Android app draws under the status bar. Browsers report its height as
// env(safe-area-inset-top), but older Android WebViews report 0 there, which let the menu
// slide under the status bar where it could be tapped by accident. In the Android app,
// if the WebView reports nothing, leave room for a typical status bar.
import { inApp } from '@amp/api'

const FALLBACK_PX = 32

export function safeArea() {
  if (!inApp() || !/Android/i.test(navigator.userAgent)) return
  const probe = document.createElement('div')
  probe.style.cssText = 'position:fixed;top:0;height:env(safe-area-inset-top,0px);visibility:hidden;pointer-events:none'
  document.body.append(probe)
  const reported = probe.getBoundingClientRect().height
  probe.remove()
  if (reported < 1) document.documentElement.style.setProperty('--amp-host-safe-top', `${FALLBACK_PX}px`)
}
