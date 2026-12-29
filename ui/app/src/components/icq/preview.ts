import type { Profile } from '../../lib/profiles'
import type { Directory } from './api'

export type Panel = 'Contacts' | 'Chats' | 'Boards' | 'Files' | 'Transfers' | 'Accounts'
export const panels: Panel[] = ['Contacts','Chats','Boards','Files','Transfers','Accounts']
export interface Preview { directory: Directory, friends: string[], panel: Panel }

// The local roster belongs to the current pairing's SQLite mirror. IDs are random,
// server-issued profile IDs. Neither account names nor ICQ numbers are unique.
export function binding(rows: Profile[] = []) {
  const mine = rows.filter(p => p.me || p.this_device)
  if (mine.length !== 1) return
  const me = mine[0]
  const device = me.devices?.find(d => d.this)?.id
  if (!device || !me.id) return
  const key = 'amp.icq.preview.1.' + JSON.stringify([device, me.id, me.uin, me.child, me.role, me.super_admin])
  return { key, me, rows }
}
export type Binding = ReturnType<typeof binding>

export function forget(scope: Binding) {
  try { if (scope) localStorage.removeItem(scope.key) } catch { /* private browsing */ }
}

export function restore(scope: Binding): Preview | undefined {
  if (!scope) return
  try {
    const data = JSON.parse(localStorage.getItem(scope.key) || 'null')
    if (!data || !Array.isArray(data.people) || !Array.isArray(data.friends) ||
        !panels.includes(data.panel) || typeof data.host !== 'boolean' ||
        !Number.isFinite(data.saved) || Math.abs(Date.now() - data.saved) > 7 * 86400000) return
    const person = (p: Profile) => ({ id:p.id, name:p.name, uin:p.uin, child:!!p.child })
    const profiles = scope.rows.filter(p => p.id !== scope.me.id && data.people.includes(p.id)).map(person)
    return {
      directory: { enabled:true, host:data.host, me:{ ...person(scope.me), admin:false }, profiles },
      friends: profiles.filter(p => data.friends.includes(p.id)).map(p => p.id),
      panel: data.panel
    }
  } catch { return }
}

// Store only IDs and panel selection. Never restore grants, messages or admin flags.
export function remember(scope: Binding, directory: Directory, friends?: string[], panel?: Panel) {
  if (!scope || scope.me.id !== directory.me.id) return
  if (!directory.enabled) return forget(scope)
  const prior = restore(scope)
  const people = directory.profiles.map(p => p.id)
  try {
    localStorage.setItem(scope.key, JSON.stringify({
      saved:Date.now(), host:directory.host, people,
      friends:(friends ?? prior?.friends ?? []).filter(id => people.includes(id)),
      panel:panel ?? prior?.panel ?? 'Contacts'
    }))
  } catch { /* live workspace also supports blocked storage */ }
}
