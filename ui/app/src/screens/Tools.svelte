<script lang="ts">
  import SpokenReview from '../components/SpokenReview.svelte'
  import { onMount } from 'svelte'
  import { Dialog } from '@amp/kit'
  import { call } from '../lib/engine'

  // Only the server itself can list and remove songs its devices sent (server.uploads / delete_upload).
  interface Upload { id: string, song_id: string, title: string, size: number, device: string, name: string | null, uploaded_at: number }
  let uploads = $state<Upload[] | null>(null)
  let confirmDel = $state<Upload | null>(null)
  async function loadUploads() { try { uploads = await call<Upload[]>('server', 'uploads', { limit: 500 }) } catch { uploads = null } }
  async function delUpload(u: Upload) {
    try { await call('server', 'delete_upload', { id: u.id }); uploads = (uploads ?? []).filter(x => x.id !== u.id); note = `Removed "${u.title}" from the server. The copy on ${u.name ?? 'that device'} is untouched.` }
    catch (e) { note = (e as Error).message || 'Couldn\'t remove it.' }
    confirmDel = null
  }
  const mb = (n: number) => n >= 1e9 ? `${(n / 1e9).toFixed(1)} GB` : `${(n / 1e6).toFixed(1)} MB`
  const when = (t: number) => new Date(t * 1000).toLocaleDateString(undefined, { month: 'short', day: 'numeric', year: 'numeric' })

  let lists: { id: string, name: string }[] = $state([])
  let dialog: 'import' | 'export' | null = $state(null)
  let path = $state('')
  let pick = $state('')
  let format = $state('m3u8')
  let note = $state('')
  let busy = $state(false)
  onMount(async () => { void loadUploads(); try { lists = await call('playlists', 'list') } catch { /* no playlists engine */ } })

  async function run(fn: () => Promise<unknown>, done: string) { busy = true; note = ''; try { await fn(); note = done; dialog = null; path = '' } catch (e) { note = (e as Error).message } finally { busy = false } }
  const soon = [
    { name: 'Tags & artwork', text: 'Fix names, tags and covers for many songs at once.', when: 'with Genius identification' },
    { name: 'Organise & duplicates', text: 'Find duplicates and tidy folders, with undo.', when: 'in a later phase' },
    { name: 'History', text: 'What played, when, and what got skipped.', when: 'in a later phase' },
    { name: 'Equalizer', text: 'Shape the sound for each output.', when: 'with the DJ engine' },
  ]
</script>

<div class="grid">
  <div class="panel wide"><SpokenReview /></div>
  <section class="panel">
    <h2>Import a playlist</h2>
    <p class="amp-help">M3U, M3U8, PLS or a text list. Songs are matched to your library; ones you don't have are skipped.</p>
    <button class="amp-btn primary" onclick={() => { path = ''; dialog = 'import' }}>Import…</button>
  </section>
  <section class="panel">
    <h2>Export a playlist</h2>
    <p class="amp-help">Save one as M3U, M3U8, PLS or text for another player.</p>
    <button class="amp-btn" disabled={!lists.length} onclick={() => { path = ''; pick = lists[0]?.id ?? ''; dialog = 'export' }}>Export…</button>
  </section>
  {#if uploads}
    <section class="panel wide">
      <h2>Sent from your devices</h2>
      <p class="amp-help">Songs your phones and PCs sent to this server. Removing one deletes only the server's copy.</p>
      {#if !uploads.length}<p class="amp-help dim">Nothing yet. On a paired device, a song's menu has Send to my server.</p>
      {:else}
        <ul class="ups">
          {#each uploads as u (u.id)}
            <li><span class="t"><b>{u.title}</b><small>{u.name ?? 'A paired device'} · {mb(u.size)} · {when(u.uploaded_at)}</small></span>
              <button class="amp-btn small" onclick={() => (confirmDel = u)}>Remove</button></li>
          {/each}
        </ul>
      {/if}
    </section>
  {/if}
  {#each soon as s}
    <section class="panel dim"><h2>{s.name}</h2><p class="amp-help">{s.text}</p><p class="when">Comes {s.when}</p></section>
  {/each}
</div>
{#if note}<p class="amp-help" role="status">{note}</p>{/if}

<Dialog open={dialog === 'import'} title="Import a playlist" onclose={() => (dialog = null)}>
  <label class="amp-help" for="imp">Full path of the playlist file</label>
  <input id="imp" class="amp-field" bind:value={path} placeholder="D:\Playlists\party.m3u8" />
  {#snippet actions()}<button class="amp-btn" onclick={() => (dialog = null)}>Cancel</button>
    <button class="amp-btn primary" disabled={busy || !path.trim()} onclick={() => run(() => call('playlists', 'import', { path: path.trim() }), 'Imported. It is in Playlists.')}>Import</button>{/snippet}
</Dialog>
<Dialog open={dialog === 'export'} title="Export a playlist" onclose={() => (dialog = null)}>
  <label class="amp-help" for="exl">Playlist</label>
  <select id="exl" class="amp-field" bind:value={pick}>{#each lists as l}<option value={l.id}>{l.name}</option>{/each}</select>
  <label class="amp-help" for="exf">Format</label>
  <select id="exf" class="amp-field" bind:value={format}>{#each ['m3u8', 'm3u', 'pls', 'txt'] as f}<option>{f}</option>{/each}</select>
  <label class="amp-help" for="exp">Save as (full path to a new file)</label>
  <input id="exp" class="amp-field" bind:value={path} placeholder="D:\Playlists\party.{format}" />
  {#snippet actions()}<button class="amp-btn" onclick={() => (dialog = null)}>Cancel</button>
    <button class="amp-btn primary" disabled={busy || !path.trim()} onclick={() => run(() => call('playlists', 'export', { id: pick, format, path: path.trim() }), 'Exported.')}>Export</button>{/snippet}
</Dialog>

<Dialog open={!!confirmDel} title="Remove from the server?" onclose={() => (confirmDel = null)}>
  {#if confirmDel}<p>"{confirmDel.title}" is deleted from this server. The original on {confirmDel.name ?? 'the device that sent it'} stays.</p>{/if}
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (confirmDel = null)}>Cancel</button>
    <button class="amp-btn danger" onclick={() => confirmDel && delUpload(confirmDel)}>Remove</button>
  {/snippet}
</Dialog>

<style>
  .wide { grid-column: 1 / -1; }
  .ups { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; max-height: 360px; overflow: auto; }
  .ups li { display: flex; align-items: center; gap: 10px; }
  .ups .t { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .ups b { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .ups small { color: var(--amp-text-dim); }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(260px, 1fr)); gap: 14px; }
  .panel { background: var(--amp-panel); border-radius: var(--amp-radius-lg); padding: 18px; display: flex; flex-direction: column; gap: 10px; align-items: flex-start; }
  .panel.dim { opacity: .7; }
  h2 { margin: 0; font-size: 17px; }
  .when { margin: 0; font-size: 12px; color: var(--amp-text-dim); }
</style>
