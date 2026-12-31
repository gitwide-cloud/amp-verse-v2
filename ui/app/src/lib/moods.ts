import { moodMatches } from './songs'
import { get, writable } from 'svelte/store'
import { call } from './engine'

export interface Mood { name: string, skips: string[], shared: boolean }
interface Owner { id: string, name: string, me?: boolean, this_device?: boolean, moods?: Mood[], mood_revision?: number }
interface Edit { name: string, song?: string, shared?: boolean }
interface Local { revision?: number, selected: string, moods: Mood[], pending: Edit[] }

let me = ''
let owner = ''
let people: Owner[] = []
let selected = ''
let override = false
const key = () => 'amp.moods.1.' + (me || 'local')
function load(): Local {
  try {
    const saved = JSON.parse(localStorage.getItem(key()) || 'null')
    if (Array.isArray(saved?.moods) && Array.isArray(saved?.pending)) return saved
  } catch { /* No persistent storage */ }
  return { selected: '', moods: [], pending: [] }
}
let local = load()
selected = local.selected
function choices() {
  return [
    ...local.moods.map(m => ({ ...m, owner: me, label: m.name })),
    ...people.filter(p => p.id !== me).flatMap(p => (p.moods ?? []).filter(m => m.shared)
      .map(m => ({ ...m, owner: p.id, label: p.name + ' · ' + m.name })))
  ]
}
function snapshot() {
  const options = choices()
  const active = options.find(m => m.owner === owner && m.name === selected)
  return { options, active, me, pending: local.pending.length }
}
export const moods = writable(snapshot())
function save() {
  try { localStorage.setItem(key(), JSON.stringify(local)) } catch { /* Keep the in-memory changes */ }
  moods.set(snapshot())
}
function merge(list: Mood[], edit: Edit) {
  let mood = list.find(m => m.name === edit.name)
  if (!mood) {
    mood = { name: edit.name, skips: [], shared: false }
    list.push(mood)
  }
  if (edit.shared !== undefined) mood.shared = edit.shared
  if (edit.song) mood.skips = [edit.song, ...mood.skips.filter(id => id !== edit.song)].slice(0, 64)
}
let sending = false
async function flush() {
  if (!me || sending || !local.pending.length) return
  const data = local
  sending = true
  try {
    while (data === local && data.pending.length) {
      const revision = await call<number>('remote', 'profile_mood', { profile: me, ...data.pending[0] })
      if (data !== local) break
      data.revision = revision
      data.pending.shift()
      save()
    }
  } catch { /* Retry on the next roster refresh */ }
  finally { sending = false }
}

export function mirrorMoods(rows: Owner[]) {
  const mine = rows.find(p => p.me || p.this_device)
  people = mine ? rows : []
  if (me !== (mine?.id ?? '')) {
    override = false
    me = owner = mine?.id ?? ''
    local = load()
    selected = local.selected
  }
  if (mine?.moods && (mine.mood_revision ?? 0) >= (local.revision ?? 0)) {
    local.revision = mine.mood_revision
    const list = mine.moods.map(m => ({ ...m }))
    for (const edit of local.pending) merge(list, edit)
    local.moods = list
  }
  save()
  void flush()
}

export function pickMood(name: string, id = me, manual = true) {
  override = manual && id !== me
  owner = id
  selected = name
  if (id === me) local.selected = name
  save()
}
function update(edit: Edit) {
  merge(local.moods, edit)
  if (me) local.pending.push(edit)
  save()
  void flush()
}
export function addMood(input: string) {
  const name = input.trim()
  if (!name || name.length > 40 || /[\x00-\x1f\x7f]/.test(name)) return 'Enter a name up to 40 characters.'
  if (local.moods.some(m => m.name.toLowerCase() === name.toLowerCase())) return 'This mood already exists.'
  if (local.moods.length >= 16) return 'You already have 16 moods.'
  update({ name })
  pickMood(name)
  return ''
}
export function shareMood(shared: boolean) {
  if (me && owner === me && selected) update({ name: selected, shared })
}
export function learnSkip(song?: string | null) {
  if (owner === me && selected && song && song.length <= 256 && !get(moods).active?.skips.includes(song))
    update({ name: selected, song })
}
export function moodSkips(): string[] {
  return moodMatches(get(moods).active?.skips ?? [])
}
export function useOwnerMood(as_profile?: string) {
  const id = as_profile || me
  if (id === owner || (id === me && override && get(moods).active)) return
  if (id === me) pickMood(local.selected, me, false)
  else pickMood(choices().find(m => m.owner === id)?.name ?? '', id, false)
}
