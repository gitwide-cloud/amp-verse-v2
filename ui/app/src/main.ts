import { mount } from 'svelte'
import Engines from './routes/dev/engines/Engines.svelte'

if (location.pathname.replace(/\/$/, '') === '/dev/engines') {
  mount(Engines, { target: document.querySelector('main')! })
} else {
  const link = document.createElement('a')
  link.href = '/dev/engines'
  link.textContent = 'Engine console'
  document.querySelector('main')!.append(link)
}
