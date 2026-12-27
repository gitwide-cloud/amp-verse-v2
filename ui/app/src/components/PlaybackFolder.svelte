<script lang="ts">
  import { onMount } from 'svelte'
  import { call, EngineError } from '../lib/engine'
  import { isAndroidApp } from '../lib/safe-area'
  import AddFolderDialog from './AddFolderDialog.svelte'

  interface Folder { path: string, custom: boolean }
  let folder = $state<Folder | null>(null)
  let picking = $state(false)
  let busy = $state(false)
  let error = $state('')
  const phone = isAndroidApp()

  async function update(path?: string) {
    busy = true
    error = ''
    try {
      folder = await call<Folder>('player', 'cache_folder', path === undefined ? {} : { path })
    } catch (e) {
      if (picking) throw e
      if (!(e instanceof EngineError && e.missing)) error = (e as Error).message
    } finally { busy = false }
  }
  onMount(() => { void update() })
</script>

{#if folder || error}
  <div class="working">
    <strong>Playback working folder</strong>
    <span class="amp-help">Temporary files for the next five songs and up to five minutes of the current audiobook file.</span>
    {#if folder}
      <span class="amp-help" role="status">{folder.custom ? 'Selected' : 'Default'} · {folder.path}</span>
      <div class="actions">
        <button class="amp-btn small" disabled={busy} onclick={() => (picking = true)}>Choose working folder…</button>
        {#if folder.custom}
          <button class="amp-btn small ghost" disabled={busy} onclick={() => update('')}>Use default</button>
        {/if}
      </div>
    {:else}
      <button class="amp-btn small" disabled={busy} onclick={() => update()}>Try again</button>
    {/if}
    {#if error}<span role="alert" class="amp-error">{error}</span>{/if}
  </div>
{/if}
{#if picking}
  <AddFolderDialog open title="Playback working folder" label="Folder name or path" placeholder="AMP Cache"
    note={phone ? 'Enter a name to create a private folder on this phone. Android may block writes to folders picked with Browse.' : 'Browse for a writable local folder or enter a name to create one in AMP Verse storage.'}
    confirm="Use this folder" onpick={update} onclose={() => (picking = false)} />
{/if}

<style>
  .working { display: grid; gap: 6px; margin-block: 12px; overflow-wrap: anywhere; }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; }
</style>
