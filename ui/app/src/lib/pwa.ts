// The web player on the LAN (issue 132): register the service worker when the app is opened in a
// browser over HTTPS from the server. Never inside the desktop or Android app.
import { inApp } from '@amp/api'

export const inBrowser = () => !inApp()
/** Opened from another device on the network (not the server's own 127.0.0.1 page). */
export const onNetwork = () => inBrowser() && !/^(127\.0\.0\.1|localhost|\[::1\])$/.test(location.hostname)
export const installed = () => matchMedia('(display-mode: standalone)').matches || (navigator as { standalone?: boolean }).standalone === true

export function registerServiceWorker() {
  if (!inBrowser() || location.protocol !== 'https:' || !('serviceWorker' in navigator)) return
  navigator.serviceWorker.register('/sw.js', { scope: '/' }).catch(() => { /* the app still works without it */ })
}
