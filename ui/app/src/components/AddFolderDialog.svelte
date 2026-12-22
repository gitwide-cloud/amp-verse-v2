<script lang="ts">
  // Register a music folder and scan it. Paths are typed because the web and server hosts
  // have no native folder picker; the desktop host can add one later.
  import { Dialog } from '@amp/kit'
  import { call } from '../lib/engine'

  let { open, onclose, onadded }: { open: boolean, onclose: () => void, onadded?: () => void } = $props()
  let path = $state('')
  let busy = $state(false)
  let error = $state('')

  async function add() {
    const p = path.trim(); if (!p) return
    busy = true; error = ''
    try {
      await call('library', 'add_folder', { path: p })
      await call('library', 'rescan', { folder: p })
      path = ''; onadded?.(); onclose()
    } catch (e) { error = (e as Error).message } finally { busy = false }
  }
</script>

<Dialog {open} title="Add a music folder" onclose={onclose}>
  <label class="amp-help" for="folder-path">Folder on this computer or server</label>
  <input id="folder-path" class="amp-field" placeholder="D:\Music  or  /home/me/Music" bind:value={path}
    onkeydown={e => e.key === 'Enter' && add()} />
  <p class="amp-help">AMP Verse reads the songs where they are. Nothing is copied or moved.</p>
  {#if error}<p class="amp-error">{error}</p>{/if}
  {#snippet actions()}
    <button class="amp-btn" onclick={onclose}>Cancel</button>
    <button class="amp-btn primary" disabled={busy || !path.trim()} onclick={add}>{busy ? 'Scanning…' : 'Add and scan'}</button>
  {/snippet}
</Dialog>
