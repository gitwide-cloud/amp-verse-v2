import '@amp/kit/tokens.css'
import '@amp/kit/buttons.css'
import '@amp/kit/skins.css'
import { mount } from 'svelte'
import App from './App.svelte'
import Engines from './routes/dev/engines/Engines.svelte'
import KitPreview from './routes/dev/kit/KitPreview.svelte'
import Launcher from './screens/Launcher.svelte'
import PlayerWindow from './components/PlayerWindow.svelte'
import { boot, skipBoot } from './lib/boot'
import { safeArea } from './lib/safe-area'
import { registerServiceWorker } from './lib/pwa'

const target = document.getElementById('app')!
const path = location.pathname.replace(/\/$/, '')

if (path === '/dev/engines') { skipBoot(); mount(Engines, { target }) }
// The screen preview uses a hash so every host serves it from "/" without a new route.
else if (location.hash.startsWith('#/dev/kit')) { skipBoot(); mount(KitPreview, { target }) }
// The server's tray window (issue 177): just the launcher, no app chrome.
else if (location.hash.startsWith('#/launcher')) { skipBoot(); mount(Launcher, { target }) }
// The desktop app's mini, micro and song-change toast windows (issue 360).
else if (/^#\/player\/(mini|micro|toast)/.test(location.hash)) {
  skipBoot(); mount(PlayerWindow, { target, props: { kind: location.hash.split('/')[2] as 'mini' | 'micro' | 'toast' } })
}
else { safeArea(); mount(App, { target }); void boot() }
registerServiceWorker()
