// Folder scans run in the background: the Add folder dialog closes at once and this keeps
// track of what's scanning so a small chip can show progress (library.scan, issue #50).
// Works with today's engine too: it just waits for rescan to finish without blocking any screen.
import { call, listen } from './engine'

export interface ScanJob {
  folder: string
  /** When the engine last said anything about it (ms). */
  seen?: number
  state: 'counting' | 'reading' | 'done' | 'failed' | 'cancelled'
  done: number | null
  total: number | null
  added: number | null
  message: string | null
}

class Scans {
  jobs: ScanJob[] = $state([])
  /** Last finished scan, for the "Scanned D:\Music: 412 songs" line. Cleared after a few seconds. */
  finished: ScanJob | null = $state(null)
  private started = false
  private clear: ReturnType<typeof setTimeout> | undefined
  private sweep: ReturnType<typeof setInterval> | undefined
  /** A scan the engine hasn't mentioned for this long is hidden (its next progress brings it back). */
  static readonly QUIET_MS = 3 * 60_000

  get running() { return this.jobs.filter(j => j.state === 'counting' || j.state === 'reading') }

  start() {
    if (this.started) return
    this.started = true
    // A missed "done" (a reconnect, a phone asleep) must not leave the chip spinning forever.
    this.sweep = setInterval(() => {
      const now = Date.now()
      if (this.jobs.some(j => now - (j.seen ?? now) > Scans.QUIET_MS)) this.jobs = this.jobs.filter(j => now - (j.seen ?? now) <= Scans.QUIET_MS)
    }, 15_000)
    listen(['library.scan'], ev => {
      const d = ev.data as Record<string, unknown>
      // New engine (#50): per-file progress for one folder. Old engine: { completed, total } folders.
      if (typeof d.folder === 'string') {
        this.update(d.folder, {
          state: (d.state as ScanJob['state']) ?? 'reading',
          done: typeof d.files_done === 'number' ? d.files_done : null,
          total: typeof d.files_total === 'number' ? d.files_total : null,
          added: typeof d.added === 'number' ? d.added : null,
          message: typeof d.message === 'string' ? d.message : null,
        })
      }
    })
  }

  /** Add a folder and scan it without making anyone wait. Resolves once the folder is added. */
  async add(folder: string) {
    this.start()
    const added = await call<{ folder?: string, job?: string | null } | null>('library', 'add_folder', { path: folder })
    const path = (added && typeof added === 'object' && added.folder) || folder
    // New engine queues the scan itself (job set). Old engine: ask for it, but don't wait.
    if (!(added && typeof added === 'object' && 'job' in added && added.job)) void this.rescan(path)
    else this.update(path, { state: 'counting', done: null, total: null, added: null, message: null })
    return path
  }

  async rescan(folder?: string) {
    this.start()
    const key = folder ?? 'All folders'
    this.update(key, { state: 'reading', done: null, total: null, added: null, message: null })
    try {
      const r = await call<Record<string, unknown>>('library', 'rescan', folder ? { folder } : {})
      // Old engine replies when the scan is over (with stats); new one replies at once with a job
      // and then reports each folder by its own name, so "All folders" has nothing left to show.
      if (!r || typeof r.job !== 'string') this.update(key, { state: 'done', done: null, total: null, added: null, message: null })
      else if (!folder) this.jobs = this.jobs.filter(j => j.folder !== key)
    } catch (e) {
      this.update(key, { state: 'failed', done: null, total: null, added: null, message: (e as Error).message })
    }
  }

  private update(folder: string, patch: Omit<ScanJob, 'folder'>) {
    const i = this.jobs.findIndex(j => j.folder === folder)
    const job = { folder, ...patch, seen: Date.now() }
    if (patch.state === 'done' || patch.state === 'failed' || patch.state === 'cancelled') {
      if (i >= 0) this.jobs.splice(i, 1)
      this.finished = job
      clearTimeout(this.clear)
      this.clear = setTimeout(() => (this.finished = null), 6000)
      return
    }
    if (i >= 0) this.jobs[i] = job; else this.jobs.push(job)
  }
}

export const scans = new Scans()

/** "Music" from "D:\Music" or "/home/me/Music". */
export const folderName = (p: string) => p.split(/[\\/]/).filter(Boolean).pop() ?? p
