import type { Deck, State } from '@amp/api/dj'
import type { Plan } from '@amp/api/dj-ai'

// Same equal-power curve as Mixer::render. DeckState.level already includes its channel fader.
function gain(cross: number, deck: Deck) {
  const phase = (cross + 1) * Math.PI / 4
  return deck === 'a' ? Math.cos(phase) : Math.sin(phase)
}

export function mixLevel(state: State | null, deck: Deck) {
  return state?.[deck].playing && !state[deck].buffering ? (state[deck].level ?? 0) * gain(state.crossfader, deck) : 0
}

// A stable reference for BPM and matching. Don't switch between tracks on individual drum hits.
export function referenceDeck(state: State | null): Deck | undefined {
  if (!state) return
  const { a, b, crossfader } = state
  const activeA = a.playing && !a.buffering, activeB = b.playing && !b.buffering
  if (activeA !== activeB) return activeA ? 'a' : 'b'
  if (!activeA) return
  const delta = a.fader * gain(crossfader, 'a') - b.fader * gain(crossfader, 'b')
  if (Math.abs(delta) > 1e-6) return delta > 0 ? 'a' : 'b'
}

// The plan uses the outgoing track's clock, even once the incoming channel is louder.
// Deck and plan events arrive separately. Hide stale or ambiguous timing until they agree.
export function plannedDeck(state: State | null, plan: Plan | null): Deck | undefined {
  if (!state || state.manual || !plan?.running || plan.manual || !plan.current) return
  const next = plan.next[0]
  if (!next) return
  const matches = (['a', 'b'] as const).filter(deck => {
    const other = deck === 'a' ? 'b' : 'a'
    return state[deck].playing && state[deck].song === plan.current &&
      (!next.deck || next.deck === other) && (!state[other].song || state[other].song === next.song)
  })
  return matches.length === 1 ? matches[0] : undefined
}
