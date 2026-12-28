<script lang="ts" module>
  export const stationDialog = $state<{ seed: { id: string, title: string } | null }>({ seed: null })
  export function stationItem(id: string, title: string) {
    return { label: 'Make Genius station…', onselect: () => { stationDialog.seed = { id, title } } }
  }
</script>
<script lang="ts">
  import { Dialog } from '@amp/kit'
  import { installed } from '../lib/modules.svelte'
  let note = $state('')
  let busy = $state(false)
  import { sendStation, type Destination } from '../lib/songStation'
  const seed = $derived(stationDialog.seed)
  async function station(target: Destination) {
    if (!seed || busy) return
    busy = true
    note = ''
    try { await sendStation(seed, target); stationDialog.seed = null }
    catch (e) { note = (e as Error).message }
    finally { busy = false }
  }
  const hasDj = $derived(installed.has('dj'))
</script>
<Dialog open={!!seed} title="Make Genius station" onclose={() => { stationDialog.seed = null; note = '' }}>
  <p>Genius finds songs that sound like {seed?.title}. Your station is saved in Playlists.</p>
  {#if note}<p role="alert">{note}</p>{/if}
  <button class="amp-btn" disabled={busy} onclick={() => station('Player')}>Play in Player</button>
  {#if hasDj}
    <button class="amp-btn" disabled={busy} onclick={() => station('DJ')}>Send to DJ</button>
    <button class="amp-btn primary" disabled={busy} onclick={() => station('DJ AI')}>Send to DJ AI</button>
  {/if}
</Dialog>
