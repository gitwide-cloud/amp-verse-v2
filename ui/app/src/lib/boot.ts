// The boot screen in index.html: your animated logo, shown before any script loads.
// It stays until the engines answer, for at least one loop of the animation, then fades out.
// If the server isn't up yet it says so and keeps trying, instead of showing a broken screen.
import { call } from './engine'

const LOOP_MS = 1080 // 9 frames × 120 ms
const el = () => document.getElementById('amp-boot')
document.getElementById('amp-boot-retry')?.addEventListener('click', () => location.reload())

export function bootStatus(text: string, stuck = false) {
  const b = el(); if (!b) return
  const s = b.querySelector('.status'); if (s) s.textContent = text
  b.classList.toggle('stuck', stuck)
}

function finish() {
  const b = el(); if (!b) return
  const wait = Math.max(0, LOOP_MS - performance.now())
  setTimeout(() => { b.classList.add('leaving'); setTimeout(() => b.remove(), 300) }, wait)
}

/** Waits for Core to answer, retrying every 2 s, then removes the boot screen. */
export async function boot() {
  let tries = 0
  for (;;) {
    try {
      await call('core', 'manifest')
      finish()
      return
    } catch {
      tries++
      bootStatus(tries < 3 ? 'Starting AMP Verse…' : 'Waiting for the AMP Verse server… still trying.', tries >= 8)
      await new Promise(r => setTimeout(r, 2000))
    }
  }
}

/** For pages that don't talk to the engines (dev routes): just remove it. */
export function skipBoot() { el()?.remove() }
