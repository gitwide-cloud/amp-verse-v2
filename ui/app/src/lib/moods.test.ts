import { moodMatches, rememberLabels } from './songs'
import { it, expect, vi } from 'vitest'
import { call } from './engine'
import { addMood, moodSkips, pickMood, useOwnerMood, mirrorMoods, learnSkip } from './moods'

vi.mock('./engine', () => ({ call: vi.fn() }))

it('starts blank, keeps skip lists separate and never trains a borrowed mood', async () => {
  vi.mocked(call).mockResolvedValue(3)
  const mine = { id: 'dad', me: true, name: 'Dad', moods: [], mood_revision: 1 }
  const peer = { id: 'n', name: 'Nora', moods: [
    { name: 'Private', shared: false, skips: ['hidden'] },
    { name: 'Sing', shared: true, skips: ['skip'] },
  ] }
  mirrorMoods([mine, peer])
  expect(moodSkips()).toEqual([])
  expect(addMood('Rock')).toBe('')
  learnSkip('first')
  expect(moodSkips()).toEqual(['first'])
  await vi.waitFor(() => expect(call).toHaveBeenCalledTimes(2))
  mirrorMoods([mine, peer])
  expect(moodSkips()).toEqual(['first'])
  useOwnerMood('n')
  expect(moodSkips()).toEqual(['skip'])
  learnSkip('private')
  expect(call).toHaveBeenCalledTimes(2)
  useOwnerMood()
  expect(moodSkips()).toEqual(['first'])
  pickMood('Sing', 'n')
  useOwnerMood()
  expect(moodSkips()).toEqual(['skip'])
  mirrorMoods([mine])
  expect(moodSkips()).toEqual([])
})

it('requires two similar skips and local analysis before demoting a related track', () => {
  rememberLabels([['a', 117, 4], ['b', 123, 5], ['c', 120, 5], ['d', 120, 9], ['e', 165, 5]]
    .map(([id, bpm, energy]) => ({ id: String(id), title: String(id), artist: null, bpm: Number(bpm), energy: Number(energy) })))
  expect(moodMatches(['a'])).toEqual(['a'])
  expect(moodMatches(['a', 'b'])).toEqual(['a', 'b', 'c'])
  expect(moodMatches(['a', 'missing'])).toEqual(['a', 'missing'])
})
