import '@amp/kit/tokens.css'
import '@amp/kit/buttons.css'
import '@amp/kit/skins.css'
import { mount } from 'svelte'
import App from './App.svelte'
import Engines from './routes/dev/engines/Engines.svelte'
import KitPreview from './routes/dev/kit/KitPreview.svelte'

const target = document.getElementById('app')!
const path = location.pathname.replace(/\/$/, '')

if (path === '/dev/engines') mount(Engines, { target })
// The screen preview uses a hash so every host serves it from "/" without a new route.
else if (location.hash.startsWith('#/dev/kit')) mount(KitPreview, { target })
else mount(App, { target })
