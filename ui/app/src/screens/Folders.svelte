<script lang="ts">
  import { scans } from '../lib/scans.svelte'
  import { onMount } from 'svelte'
  import { HoldButton } from '@amp/kit'
  import { call } from '../lib/engine'
  import AddFolderDialog from '../components/AddFolderDialog.svelte'

  let folders: string[] = $state([])
  let stats: { songs: number, folders: number, total_size: number, last_scan: number | null } | null = $state(null)
  let adding = $state(false)
  let note = $state('')

  async function load() {
    try { folders = await call<string[]>('library', 'folders'); stats = await call('library', 'stats') } catch (e) { note = (e as Error).message }
  }
  onMount(load)
  // Counts and the folder list change when a scan ends.
  $effect(() => { if (scans.finished) void load() })
  async function act(fn: () => Promise<unknown>, done = '') { note = ''; try { await fn(); note = done; await load() } catch (e) { note = (e as Error).message } }
  const size = (b: number) => b > 1e9 ? `${(b / 1e9).toFixed(1)} GB` : `${Math.round(b / 1e6)} MB`
</script>

<section class="panel">
  <h2>Music folders</h2>
  {#if stats}<p class="amp-help">{stats.songs} songs · {size(stats.total_size)} · {stats.last_scan ? `last scanned ${new Date(stats.last_scan).toLocaleString()}` : 'not scanned yet'}</p>{/if}
  {#if note}<p class="amp-help" role="status">{note}</p>{/if}
  {#if !folders.length}<p class="amp-help">No folders yet. Add the folder where your music lives. Nothing is copied or moved.</p>{/if}
  <ul>
    {#each folders as f (f)}
      <li><span class="path">{f}</span>
        <button class="amp-btn small" onclick={() => void scans.rescan(f)} disabled={scans.jobs.some(j => j.folder === f)}>{scans.jobs.some(j => j.folder === f) ? 'Scanning…' : 'Scan'}</button>
        <HoldButton label="Hold to remove" done="Removed" onconfirm={() => act(() => call('library', 'remove_folder', { path: f }), 'Folder removed. Your files are untouched.')} />
      </li>
    {/each}
  </ul>
  <div class="row">
    <button class="amp-btn primary" onclick={() => (adding = true)}>+ Add folder</button>
    <button class="amp-btn" disabled={scans.running.length > 0 || !folders.length} onclick={() => void scans.rescan()}>{scans.running.length ? 'Scanning in the background…' : 'Scan all now'}</button>
  </div>
</section>
<AddFolderDialog open={adding} onclose={() => (adding = false)} onadded={load} />

<style>
  .panel { background: var(--amp-panel); border-radius: var(--amp-radius-lg); padding: 18px; display: flex; flex-direction: column; gap: 10px; max-width: 860px; }
  h2 { margin: 0; font-size: 18px; }
  ul { list-style: none; margin: 0; padding: 0; }
  li { display: flex; align-items: center; gap: 10px; padding: 8px 0; border-top: 1px solid var(--amp-line); flex-wrap: wrap; }
  .path { flex: 1 1 240px; min-width: 0; font-family: ui-monospace, Menlo, monospace; font-size: 13px; overflow-wrap: anywhere; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; }
</style>
