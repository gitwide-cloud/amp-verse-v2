<script lang="ts">
  // Library › Backups (issue 360): how this device's backup to the server stands, and which
  // folders back up or stay private on this device. The switch is the folder's visibility:
  // Private folders never leave the device (library.set_visibility {folder}).
  import { onMount } from 'svelte'
  import { call, listen } from '../lib/engine'

  interface Status { state?: string, playlist_error?: string | null, playlists?: number, verified?: number, matched?: number, analyzed?: number, pending?: number }
  interface Folder { path: string, visibility: 'public' | 'unlisted' | 'private' | null }
  let status = $state<Status | null>(null)
  let folders: Folder[] = $state([])
  let problem = $state('')
  let busy = $state('')

  async function load() {
    problem = ''
    try { status = await call<Status>('library', 'backup_status', {}) } catch (e) { status = null; problem = (e as Error).message }
    try { folders = (await call<{ folders: Folder[] }>('library', 'folder_visibility', {})).folders } catch { folders = [] }
  }
  onMount(() => { void load(); return listen(['library.backup', 'library.visibility'], () => void load()) })

  const STATE: Record<string, { text: string, tone: 'ok' | 'warn' | 'dim' }> = {
    up_to_date: { text: 'Up to date', tone: 'ok' }, done: { text: 'Up to date', tone: 'ok' },
    running: { text: 'Backing up…', tone: 'warn' }, backing_up: { text: 'Backing up…', tone: 'warn' },
    waiting_for_wifi: { text: 'Waiting for Wi-Fi', tone: 'warn' }, waiting_for_server: { text: 'Waiting for the server', tone: 'dim' },
    off: { text: 'Off', tone: 'dim' }, no_server: { text: 'No server paired', tone: 'dim' },
  }
  const shownState = $derived.by(() => {
    const st = status?.state
    return st ? STATE[st] ?? { text: st.replace(/_/g, ' '), tone: 'dim' as const } : null
  })
  const total = $derived((status?.verified ?? 0) + (status?.pending ?? 0))
  const pct = $derived(total ? Math.round(((status?.verified ?? 0) / total) * 100) : shownState?.tone === 'ok' ? 100 : 0)

  async function setFolder(f: Folder, backup: boolean) {
    busy = f.path
    try {
      // Back up clears the override; an engine that wants a value gets the library default, unlisted.
      try { await call('library', 'set_visibility', { folder: f.path, visibility: backup ? null : 'private' }) }
      catch (e) { if (!backup) throw e; await call('library', 'set_visibility', { folder: f.path, visibility: 'unlisted' }) }
      await load()
    }
    catch (e) { problem = (e as Error).message } finally { busy = '' }
  }
</script>

<div class="backups">
  <section class="card" aria-label="This device's backup">
    <div class="row1">
      <span class="dot {shownState?.tone ?? 'dim'}" aria-hidden="true"></span>
      <b>This device</b>
      {#if shownState}<span class="state {shownState.tone}">{shownState.text}{#if status?.pending && shownState.tone === 'warn'} · {status.pending.toLocaleString()} to go{/if}</span>{/if}
    </div>
    {#if status}
  {#if status?.playlist_error}<p role="status">Playlist sync will retry. {status.playlist_error}</p>{/if}
      <div class="bar" aria-hidden="true"><span style:width="{pct}%"></span></div>
      <p class="detail">
        {(status.verified ?? 0).toLocaleString()} songs saved on the server{#if status.matched} · {status.matched.toLocaleString()} already there{/if}{#if status.playlists} · {status.playlists.toLocaleString()} playlists{/if}
      </p>
    {:else if problem}
      <p class="detail">Backup status isn't available here: {problem}</p>
    {/if}
  </section>

  <section aria-label="Folders on this device">
    <h2>This device's folders</h2>
    {#if !folders.length}<p class="detail">No music folders yet. Add one in Library › Folders.</p>{/if}
    <ul>
      {#each folders as f (f.path)}
        {@const priv = f.visibility === 'private'}
        <li>
          <div class="t"><code>{f.path}</code><small>{priv ? 'Stays on this device' : 'Backed up to the server'}</small></div>
          <div class="seg" role="radiogroup" aria-label="Backup for {f.path}">
            <button role="radio" aria-checked={!priv} class:on={!priv} class="up" disabled={busy === f.path} onclick={() => setFolder(f, true)}>Back up</button>
            <button role="radio" aria-checked={priv} class:on={priv} class="pv" disabled={busy === f.path} onclick={() => setFolder(f, false)}>Private</button>
          </div>
        </li>
      {/each}
    </ul>
    {#if problem && folders.length}<p class="amp-error">{problem}</p>{/if}
  </section>
</div>

<style>
  .backups { display: flex; flex-direction: column; gap: 22px; max-width: 900px; }
  .card { padding: 18px; border-radius: var(--amp-radius-lg); background: var(--amp-panel); border: 1px solid var(--amp-line); display: flex; flex-direction: column; gap: 10px; }
  .row1 { display: flex; align-items: center; gap: 10px; }
  .dot { width: 10px; height: 10px; border-radius: 50%; background: var(--amp-text-dim); }
  .dot.ok { background: var(--amp-ok); } .dot.warn { background: var(--amp-warn); }
  .state { margin-left: auto; font-weight: 700; font-size: 13px; }
  .state.ok { color: var(--amp-ok); } .state.warn { color: var(--amp-warn); } .state.dim { color: var(--amp-text-muted); }
  .bar { height: 6px; border-radius: 3px; background: var(--amp-raised); overflow: hidden; }
  .bar span { display: block; height: 100%; background: var(--amp-accent); }
  .detail { margin: 0; color: var(--amp-text-muted); font-size: 13px; }
  h2 { margin: 0 0 10px; font-size: 18px; font-weight: 800; }
  ul { list-style: none; margin: 0; padding: 0; border: 1px solid var(--amp-line); border-radius: var(--amp-radius-md); }
  li { display: flex; align-items: center; gap: 14px; padding: 12px 14px; border-top: 1px solid var(--amp-line); }
  li:first-child { border-top: 0; }
  .t { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  code { font: 13px ui-monospace, Consolas, monospace; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  small { color: var(--amp-text-muted); }
  .seg { display: inline-flex; border: 1px solid var(--amp-border); border-radius: var(--amp-radius-pill); overflow: hidden; flex: none; }
  .seg button { padding: 7px 14px; border: 0; background: none; color: var(--amp-text-muted); font: 700 13px var(--amp-font); cursor: pointer; }
  .seg .up.on { background: var(--amp-accent); color: var(--amp-on-accent); }
  .seg .pv.on { background: var(--amp-text); color: var(--amp-on-text); }
</style>
