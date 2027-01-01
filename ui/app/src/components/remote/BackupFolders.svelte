<script lang="ts">
  // Backup from this device, in your own profile (Remote › Profiles). Each music folder on this
  // device is either backed up to your server or kept private on this device. Private folders
  // never leave the device. Songs that reach the server are always listed there.
  // Engine: library.folders, library.folder_visibility (issue 345), library.set_visibility {folder},
  // library.backup_status and the library.backup announcement.
  import { onMount } from 'svelte'
  import { call, listen, EngineError } from '../../lib/engine'

  type Mode = 'backup' | 'private'
  interface Backup { state?: 'checking' | 'uploading' | 'retrying' | 'analyzing' | 'complete' | 'waiting_for_server', playlist_error?: string | null, playlists?: number | null, verified?: number, matched?: number, analyzed?: number, pending?: number }

  let folders: string[] = $state([])
  let mode: Record<string, Mode> = $state({})
  let known = $state(false)
  let backup = $state<Backup | null>(null)
  let missing = $state(false)
  let note = $state('')
  let busy = $state('')
  const notYet = (e: unknown) => e instanceof EngineError && (e.code === 'not_implemented' || e.code === 'bad_params' || e.missing)

  async function load() {
    try { folders = await call<string[]>('library', 'folders', {}) } catch { folders = [] }
    try {
      const r = await call<{ folders: { path: string, visibility: string | null }[] }>('library', 'folder_visibility', {})
      mode = Object.fromEntries(r.folders.map(f => [f.path, f.visibility === 'private' ? 'private' : 'backup'])); known = true
    } catch { known = false }
    try { backup = await call<Backup | null>('library', 'backup_status', {}); missing = false } catch (e) { if (notYet(e)) missing = true }
  }
  onMount(() => {
    void load()
    return listen(['library.backup', 'library.changed'], ev => { if (ev.topic === 'library.backup') backup = ev.data as Backup; else void load() })
  })

  async function set(path: string, m: Mode) {
    const before = mode[path]
    mode = { ...mode, [path]: m }; note = ''; busy = path
    try {
      // Private keeps the folder off the server; Back up uses Unlisted (home only), which is backed up.
      await call('library', 'set_visibility', { folder: path, visibility: m === 'private' ? 'private' : 'unlisted' })
      note = m === 'private' ? 'This folder stays on this device. It won\'t be backed up.' : 'This folder is backed up to your server.'
    } catch (e) {
      mode = { ...mode, [path]: before }
      note = notYet(e) ? 'Choosing folders arrives with the next update.' : (e as Error).message
    } finally { busy = '' }
  }
  const modeOf = (p: string): Mode => mode[p] ?? 'backup'
  const saved = $derived((backup?.verified ?? 0) + (backup?.matched ?? 0))
  const line = $derived.by(() => {
    const b = backup
    if (missing) return 'Backup arrives with the next update.'
    if (!b || !b.state) return 'Backup starts once this device is paired with your server.'
    switch (b.state) {
      case 'checking': return 'Checking what your server already has…'
      case 'uploading': return `Backing up… ${saved} saved, ${b.pending ?? 0} to go.`
      case 'retrying': return `${saved} saved. ${b.pending ?? 0} waiting; it tries again on its own.`
      case 'analyzing': return `${saved} saved. Your server is analysing them.`
      case 'complete': return `Up to date. ${saved} song${saved === 1 ? '' : 's'} on your server${b.playlists ? `, plus ${b.playlists} playlist${b.playlists === 1 ? '' : 's'}` : ''}.`
      case 'waiting_for_server': return 'Waiting for your server. Backup carries on when it\'s reachable.'
    }
    return ''
  })
</script>

<div class="backup">
  <h3>Backup from this device</h3>
  <p class="status" role="status">{line}</p>
  {#if backup?.playlist_error}<p role="status">Playlist sync will retry. {backup.playlist_error}</p>{/if}
  <p class="meta">Folders set to <b>Back up</b> are copied to your server automatically. <b>Private</b> folders stay on this device and never go to the server.</p>
  {#if !folders.length}
    <p class="meta">No music folders on this device yet. Add one in Library › Folders.</p>
  {:else}
    <ul>
      {#each folders as f (f)}
        <li>
          <span class="path" title={f}>{f}</span>
          <div class="seg" role="radiogroup" aria-label="Backup for {f}">
            <button role="radio" aria-checked={modeOf(f) === 'backup'} class:on={modeOf(f) === 'backup'} disabled={busy === f} onclick={() => set(f, 'backup')}>Back up</button>
            <button role="radio" aria-checked={modeOf(f) === 'private'} class:on={modeOf(f) === 'private'} class:priv={modeOf(f) === 'private'} disabled={busy === f} onclick={() => set(f, 'private')}>Private</button>
          </div>
        </li>
      {/each}
    </ul>
    {#if !known}<p class="meta">Folders show Back up until you choose.</p>{/if}
  {/if}
  {#if note}<p class="meta" role="status">{note}</p>{/if}
</div>

<style>
  .backup { display: flex; flex-direction: column; gap: 8px; }
  h3 { margin: 0; font-size: 14px; }
  .status { margin: 0; font-weight: 600; font-size: 14px; }
  .meta { margin: 0; font-size: 13px; color: var(--amp-text-dim); }
  .meta b { color: var(--amp-text-soft); }
  ul { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; }
  li { display: flex; align-items: center; gap: 10px; padding: 8px 0; border-top: 1px solid var(--amp-line); flex-wrap: wrap; }
  .path { flex: 1 1 220px; min-width: 0; font-family: ui-monospace, Menlo, monospace; font-size: 13px; overflow-wrap: anywhere; }
  .seg { display: inline-flex; padding: 3px; gap: 2px; border-radius: 999px; background: var(--amp-raised-low); }
  .seg button { height: 28px; padding: 0 14px; border: 0; border-radius: 999px; background: transparent; color: var(--amp-text-soft); font: inherit; font-size: 13px; font-weight: 700; cursor: pointer; }
  .seg button.on { background: var(--amp-accent); color: var(--amp-on-accent, var(--amp-bg)); }
  .seg button.on.priv { background: var(--amp-text); color: var(--amp-bg); }
</style>
