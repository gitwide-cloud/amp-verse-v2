export type Played = { id:string, time:number }
export const historyRevision = $state({ value:0 })
export function recent(owner?:string):Played[] {
  try {
    const data = JSON.parse(localStorage.getItem('amp.recent.' + (owner || 'local')) || '[]')
    return Array.isArray(data) ? data : []
  } catch { return [] }
}
export function rememberPlay(owner:string | undefined, id:string) {
  const items = recent(owner).filter(item=>item.id !== id)
  try {
    localStorage.setItem('amp.recent.' + (owner || 'local'), JSON.stringify([{id,time:Date.now()}, ...items.slice(0,99)]))
    historyRevision.value = Date.now()
  } catch { /* Playback can continue when device storage is full. */ }
}
