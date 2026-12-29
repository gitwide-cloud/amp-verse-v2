import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { binding, forget, remember, restore } from './preview'
import type { Profile } from '../../lib/profiles'

const me: Profile = {
  id:'a', name:'Dad', uin:'0001111', visibility:'public', role:'admin',
  me:true, devices:[{ id:'paired', this:true, name:'Phone' }]
}
const peer: Profile = { id:'b', name:'Mom', visibility:'public', devices:[] }
const scope = binding([me, peer])
const live = { enabled:true, host:false, me:{...me,admin:true,child:false}, profiles:[{...peer,child:false,mine:true}] }

beforeEach(() => {
  const data = new Map<string,string>()
  vi.stubGlobal('localStorage', {
    setItem:(key:string,value:string) => data.set(key,value),
    getItem:(key:string) => data.get(key),
    removeItem:(key:string) => data.delete(key)
  })
})
afterEach(() => { vi.unstubAllGlobals(); vi.restoreAllMocks() })

test('saved view restores the panel and active roster names without resurrecting permissions', () => {
  remember(scope, live, ['b'], 'Chats')
  remember(scope, live)
  const saved = restore(binding([me,{...peer,name:'New name'}]))
  expect(saved?.panel).toBe('Chats')
  expect(saved?.friends).toEqual(['b'])
  expect(saved?.directory.me.admin).toBe(false)
  expect(saved?.directory.profiles[0]).toMatchObject({name:'New name'})
  expect(saved?.directory.profiles[0].mine).toBeUndefined()
  expect(localStorage.getItem(scope!.key)).not.toContain('Mom')
  expect(restore(binding([me]))?.friends).toEqual([])
})
test('a relink, role change or different server-issued ID cannot reuse contacts', () => {
  remember(scope,live,['b'])
  for (const other of [{...me,id:'other'},{...me,child:true},{...me,role:'user' as const},
    {...me,devices:[{id:'other',name:'Phone',this:true}]}]) {
    expect(restore(binding([other,peer]))).toBeUndefined()
  }
  expect(restore(binding([]))).toBeUndefined()
  forget(scope)
  expect(restore(scope)).toBeUndefined()
})
test('disabled, expired or malformed previews never open', () => {
  remember(scope,live)
  remember(scope,{...live,enabled:false})
  expect(restore(scope)).toBeUndefined()
  remember(scope,live)
  vi.spyOn(Date,'now').mockReturnValue(Date.now()+8*86400000)
  expect(restore(scope)).toBeUndefined()
  localStorage.setItem(scope!.key,'{')
  expect(restore(scope)).toBeUndefined()
})
