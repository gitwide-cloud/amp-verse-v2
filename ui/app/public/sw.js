// AMP Verse web player (issue 132): keeps the app itself available offline-fast.
// Only the app shell is cached. Music, artwork, the API and pairing always go to the server.
const CACHE = 'amp-shell-v1'
const SHELL = ['/', '/manifest.webmanifest', '/icon-192.png', '/icon-512.png', '/apple-touch-icon.png', '/boot.webp', '/boot.gif', '/boot-still.png']
const NEVER = /^\/(api|media|web)(\/|$)/

self.addEventListener('install', e => { e.waitUntil(caches.open(CACHE).then(c => c.addAll(SHELL)).then(() => self.skipWaiting())) })
self.addEventListener('activate', e => {
  e.waitUntil(caches.keys().then(keys => Promise.all(keys.filter(k => k !== CACHE).map(k => caches.delete(k)))).then(() => self.clients.claim()))
})
self.addEventListener('fetch', e => {
  const url = new URL(e.request.url)
  if (e.request.method !== 'GET' || url.origin !== location.origin || NEVER.test(url.pathname)) return
  if (e.request.mode === 'navigate') {
    // The page itself: newest from the server, the cached copy only when the server can't be reached.
    e.respondWith(fetch(e.request).then(r => { if (r.ok) caches.open(CACHE).then(c => c.put('/', r.clone())); return r }).catch(() => caches.match('/')))
    return
  }
  if (url.pathname.startsWith('/assets/')) {
    // Built files have a hash in their name, so a cached one never goes stale.
    e.respondWith(caches.match(e.request).then(hit => hit || fetch(e.request).then(r => { if (r.ok) { const copy = r.clone(); caches.open(CACHE).then(c => c.put(e.request, copy)) } return r })))
  }
})
