import { icq } from './api'

type Entry = { sender:string, board:boolean, file:boolean, count:number }
export const unread = $state({ rows: [] as Entry[], requests: 0 })
let version = 0
export function clearCounts() {
  version++
  unread.rows = []
}
export async function refreshCounts() {
  if (document.hidden) return
  const request = ++version
  try {
    const result = await icq<{ counts?:Entry[] }>('contacts', {unread:true})
    if (request === version) unread.rows = result.counts ?? []
  } catch { if (request === version) unread.rows = [] }
}
export function countFor(peer:string) {
  return unread.rows.reduce((n,r) => n + (!r.board && r.sender === peer ? r.count : 0), 0)
}
