import { expect, it } from 'vitest'
import { encodeShare, readShare } from './share'
it('opens only supported references, preserving selected note text', () => {
  for (const item of [
    {kind:'note', id:'', title:'0:15', text:'one note'},
    {kind:'book', id:'a'.repeat(64), title:'Book'},
    {kind:'list', id:'pc:123', title:'Mix'}
  ] as const) expect(readShare(encodeShare(item))).toEqual(item)
  expect(readShare('AMP-SHARE:1:{')).toBeUndefined()
  expect(readShare(encodeShare({kind:'list', id:'../private', title:'x'}))).toBeUndefined()
})
it('preserves the original playlist owner and rejects invalid profile IDs', () => {
  const item = {kind:'list', id:'pc:123', title:'Mix', owner:'family_2'} as const
  expect(readShare(encodeShare(item))).toEqual(item)
  expect(readShare(encodeShare({...item,owner:'../other'}))).toBeUndefined()
})
