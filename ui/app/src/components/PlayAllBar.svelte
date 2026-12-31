<script lang="ts">
  // Play the whole library (or what a search shows): in order or shuffled, with Shuffle and Repeat.
  // Songs switched to skip are left out.
  import { Icon } from '@amp/kit'
  import { player } from '../lib/player.svelte'
  import { allSongIds } from '../lib/songs'
  import { skips } from '../lib/skips.svelte'

  let { query = '', getIds, onerror }: { query?: string, getIds?: () => Promise<string[]>, onerror?: (m: string) => void } = $props()
  let busy = $state(false)
  async function go(shuffle: boolean) {
    busy = true
    try {
      const ids = skips.playable(await (getIds ? getIds() : allSongIds(query.trim())))
      if (!ids.length) { onerror?.('Nothing to play: every song here is set to skip.'); return }
      await player.playAll(ids, shuffle)
    } catch (e) { onerror?.((e as Error).message) } finally { busy = false }
  }
  const repeatName = $derived(player.repeat === 'off' ? 'Repeat off' : player.repeat === 'all' ? 'Repeat all' : 'Repeat one')
</script>

<div class="pab" role="group" aria-label="Play {query.trim() ? 'these songs' : 'your library'}">
  <button class="amp-btn primary" disabled={busy} onclick={() => go(player.shuffle)}><Icon name="play" size={16} /> {query.trim() ? 'Play these' : 'Play all'}</button>
  <button class="amp-btn" disabled={busy} onclick={() => go(true)}><Icon name="shuffle" size={16} /> Shuffle</button>
  <span class="grow"></span>
  <button class="mode" class:on={player.shuffle} aria-pressed={player.shuffle} aria-label="Shuffle {player.shuffle ? 'on' : 'off'}" title="Shuffle {player.shuffle ? 'on' : 'off'}"
    onclick={() => player.setShuffle(!player.shuffle)}><Icon name="shuffle" size={18} /></button>
  <button class="mode" class:on={player.repeat !== 'off'} aria-label={repeatName} title={repeatName}
    onclick={() => player.cycleRepeat()}><Icon name={player.repeat === 'one' ? 'repeat-one' : 'repeat'} size={18} /></button>
</div>

<style>
  .pab { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .pab .amp-btn { display: inline-flex; align-items: center; gap: 6px; }
  .grow { flex: 1; }
  .mode { width: 40px; height: 40px; display: grid; place-items: center; border-radius: 20px; border: 1px solid var(--amp-line); background: none; color: var(--amp-text-dim); cursor: pointer; }
  .mode.on { color: var(--amp-accent); border-color: var(--amp-accent); }
</style>
