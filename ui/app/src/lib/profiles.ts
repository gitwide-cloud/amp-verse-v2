import { mirrorMoods, type Mood } from './moods'
export type Visibility = 'public' | 'unlisted' | 'private'
export type Rating = 'all' | 'teen' | 'explicit' | 'adult'
export interface Device { id: string, name: string, kind?: string, last_seen?: number, this?: boolean }
interface Avatar { kind: 'letter' | 'emoji' | 'image', emoji?: string, url?: string }
export interface Profile {
  moods?: Mood[]
  mood_revision?: number
  id: string, uin?: string, uin_generated?: boolean, name: string, color?: string, avatar?: Avatar, visibility: Visibility, devices: Device[],
  super_admin?: boolean, can_install_owner?: boolean, can_promote?: boolean,
  me?: boolean, role?: 'admin' | 'user', child?: boolean, parents?: string[], max_rating?: Rating,
  allow_unrated?: boolean, has_password?: boolean, can_view?: boolean, why?: string | null,
  manage?: boolean, this_device?: boolean,
  // Changes the server has accepted but not applied yet (role, child, parents, limits).
  pending?: Partial<{ role: 'admin' | 'user', child: boolean, parents: string[], max_rating: Rating, allow_unrated: boolean }> | null, can_bypass?: boolean
  notify_requests?: boolean
  needs_approval?: boolean
  link_status?: 'pending' | 'approved'
  link_requests?: { request: string, name: string, expires: number }[]
}

import { hostCommand, inApp } from '@amp/api'
import { writable } from 'svelte/store'
import { call, EngineError, listen } from './engine'

interface Snapshot { rows?: Profile[], error?: string, missing?: boolean }
let rows: Profile[] | undefined
export function linkedDeviceName(id: string) {
  return rows?.find(p => p.me || p.this_device)?.devices?.find(d => d.id === id)?.name
}
let revision = 0
let pending: Promise<void> | undefined
let checked = 0
let rosterError = false
let session = 0
export const libraryPreview = writable<{ lists?: unknown[], songs?: unknown[], total?: number }>({})
function clearPreview() {
  session++
  libraryPreview.set({})
  profilePanel.selected = ''
}
let writes = Promise.resolve()
export const profileNotice = writable('')
export type ProfileEdit = [method: string, fields: Record<string, unknown>]

export function queueProfile(id: string, edits: ProfileEdit[]) {
  const scope = session
  profileNotice.set('Changes pending')
  const job = writes.then(async () => {
    let confirmed = 0
    let message = 'Changes saved'
    try {
      for (const [method, fields] of edits) {
        if (scope !== session) return false
        try {
          await call('icq', method, { profile: id, ...fields })
        } catch (error) {
          if (scope !== session) return false
          const timeout = error instanceof EngineError && error.code === 'timeout'
          if (!timeout) throw error
          // A lost reply can follow a committed write. Verify before resending.
          await refreshProfiles(true)
          if (scope !== session) return false
          const row = rows?.find(p => p.id === id)
          const actual: Record<string, unknown> = { ...row, ...row?.pending }
          if (!row || !Object.entries(fields).every(([k,v]) => JSON.stringify(actual[k]) === JSON.stringify(v))) {
            await call('icq', method, { profile: id, ...fields })
          }
        }
        confirmed++
      }
    } catch (e) {
      const reason = e instanceof Error ? e.message : String(e)
      message = (confirmed ? 'Some changes saved. Remaining changes failed. ' : 'Changes failed. ') + reason
    }
    if (scope !== session) return false
    profileNotice.set(message)
    if (inApp() && /Android/i.test(navigator.userAgent)) {
      void hostCommand('profile_notice', { message }).catch(() => {})
    } else if (document.hidden && typeof Notification !== 'undefined' && Notification.permission === 'granted') {
      try { new Notification('AMP Verse · Profile', { body: message }) } catch { /* In-app notice stays available. */ }
    }
    await refreshProfiles(true)
    return confirmed === edits.length
  })
  writes = job.then(() => {})
  return job
}
export const profilePanel = { selected: '' }

// The engine owns the scoped SQLite mirror. Share only the current session in memory.
export const roster = writable<Snapshot>({}, () => {
  const poll = () => {
    if (!document.hidden && Date.now() - checked >= 15000) void refreshProfiles()
  }
  const resume = () => { if (!document.hidden) void refreshProfiles() }
  const stop = listen(['icq.profiles', 'server.summary_changed', 'server.identity_changed'], a => {
    if (a.topic === 'server.identity_changed') { resetProfiles(); return resume() }
    if (a.topic !== 'server.summary_changed') return resume()
    const result = a.data as { error?: string, denied?: boolean }
    if (result.denied) resetProfiles()
    if (result.error) { rosterError = true; roster.set({ rows, error: result.error }) }
    else void refreshProfiles()
  })
  document.addEventListener('visibilitychange', resume)
  window.addEventListener('online', resume)
  const timer = setInterval(poll, 15000)
  queueMicrotask(poll)
  return () => {
    clearInterval(timer)
    stop()
    document.removeEventListener('visibilitychange', resume)
    window.removeEventListener('online', resume)
  }
})

export function resetProfiles() {
  clearPreview()
  profileNotice.set('')
  revision++
  pending = undefined
  rows = undefined
  mirrorMoods([])
  checked = 0
  profilePanel.selected = ''
  roster.set({})
}

export function refreshProfiles(force = false): Promise<void> {
  if (pending && !force) return pending
  const ticket = ++revision
  pending = (async () => {
    try {
      // Paint the local snapshot first. Check out changes without blocking that render.
      for (const fresh of rows || force ? [true] : [false, true]) {
        const result = await call<Profile[] | {profiles: Profile[]}>('icq', 'profiles', fresh ? { refresh: true, wait: force } : {})
        if (ticket !== revision) return
        const next = Array.isArray(result) ? result : result?.profiles
        if (!Array.isArray(next)) throw new Error('Invalid profile list.')
        const owner = (list?: Profile[]) => list?.find(p => p.me || p.this_device)?.id
        if (owner(rows) !== owner(next)) clearPreview()
        const changed = rosterError || JSON.stringify(rows) !== JSON.stringify(next)
        rows = next
        mirrorMoods(next)
        rosterError = false
        if (changed) roster.set({ rows })
      }
      checked = Date.now()
    } catch (e) {
      if (ticket !== revision) return
      const missing = e instanceof EngineError && e.missing
      if (missing || (e instanceof EngineError && e.code === 'denied')) {
        if (rows) clearPreview()
        rows = undefined
        mirrorMoods([])
      }
      rosterError = true
      roster.set({ rows, missing, error: e instanceof Error ? e.message : 'Server unavailable.' })
    } finally {
      if (ticket === revision) pending = undefined
    }
  })()
  return pending
}
