<script lang="ts">
  import type { PlaybackMemory, PlaybackOwner } from '@amp/api/player'
  import { clock, player } from '../lib/player.svelte'
  import { readMemory, resumeSaved } from '../lib/resume'

  let { owner, title }: { owner: PlaybackOwner, title?: (id: string) => string | undefined } = $props()
  let saved = $state.raw<PlaybackMemory | null>(null)
  let busy = $state(false)
  let error = $state('')
  const labels = { music: 'music', bookshelf: 'book', podcasts: 'episode' }
  const active = $derived(player.status !== 'stopped' && (
    owner === 'music' ? player.queueIndex !== null :
    owner === 'bookshelf' ? player.song?.startsWith('book:') :
    player.queueIndex === null && player.song && !player.song.startsWith('book:')
  ))

  $effect(() => {
    let cancelled = false
    saved = null
    if (!active) {
      void readMemory(owner).then(item => { if (!cancelled) saved = item })
    }
    return () => { cancelled = true }
  })

  async function resume(item: PlaybackMemory) {
    if (busy) return
    busy = true
    error = ''
    try {
      await resumeSaved(item)
    } catch (e) {
      error = e instanceof Error ? e.message : 'Could not resume playback. Try again.'
    } finally { busy = false }
  }
</script>

{#if saved && !active}
  {@const item = saved}
  <div class="resume">
    <button class="amp-btn" disabled={busy} onclick={() => resume(item)}>
      {busy ? 'Resuming…' : 'Resume ' + (title?.(item.id) || labels[owner]) + ' · ' + clock(item.seconds)}
      {#if !busy && item.queue_index !== null} · track {item.queue_index + 1} of {item.ids.length}{/if}
    </button>
  </div>
{/if}
{#if error}<p role="alert">{error}</p>{/if}

<style>
  .resume { padding: 6px 12px; min-width: 0; }
  button { min-height: 48px; max-width: 100%; white-space: normal; overflow-wrap: anywhere; }
</style>
