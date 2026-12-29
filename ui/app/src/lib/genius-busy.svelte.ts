// Is Genius working? Drives the Library menu icon (issue 360): busy while any Genius job is queued or
// running, idle again 2 s after the queue empties. Polls genius.queue and listens for progress.
import { call, listen } from './engine'

class GeniusBusy {
  busy = $state(false)
  private started = false
  private idleTimer: ReturnType<typeof setTimeout> | null = null

  start() {
    if (this.started) return
    this.started = true
    listen(['genius.progress'], () => this.set(true))
    listen(['genius.done'], () => void this.check())
    void this.check()
    setInterval(() => void this.check(), 5000)
  }

  private checking = false
  async check() {
    if (this.checking) return
    this.checking = true
    try { this.set((await call<unknown[]>('genius', 'queue', {})).length > 0) }
    catch { this.set(false) } // Lite and phones without Genius: never busy
    finally { this.checking = false }
  }

  /** Busy shows at once; idle waits 2 s so a run of jobs doesn't flicker. */
  set(busy: boolean) {
    if (busy) { if (this.idleTimer) clearTimeout(this.idleTimer); this.idleTimer = null; this.busy = true; return }
    if (!this.busy || this.idleTimer) return
    this.idleTimer = setTimeout(() => { this.busy = false; this.idleTimer = null }, 2000)
  }
}

export const geniusBusy = new GeniusBusy()
