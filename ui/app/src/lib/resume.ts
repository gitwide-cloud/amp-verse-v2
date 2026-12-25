import type { PlaybackMemory, PlaybackOwner } from '@amp/api/player'
import { call } from './engine'

type Memories = Record<PlaybackOwner, PlaybackMemory | null>

export async function readMemory(owner: PlaybackOwner) {
  // Older hosts don't have playback memory. Browsing never changes the active source.
  const memory = await call<Memories>('player', 'memory').catch(() => null)
  return memory?.[owner] ?? null
}

export async function resumeSaved({ owner, id }: PlaybackMemory) {
  await call('player', 'restore', { owner, id })
  await call('player', 'play')
}
