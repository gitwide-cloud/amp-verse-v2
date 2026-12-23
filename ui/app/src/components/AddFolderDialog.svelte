<script lang="ts">
  // Register a music folder and scan it. Type a path, or Browse the folders on the machine
  // AMP Verse runs on (library.browse, issue #49). Browsing works the same in the app, the
  // server's web page and from a phone, because the engine lists the folders, not the browser.
  import { Dialog } from '@amp/kit'
  import { call, EngineError } from '../lib/engine'
  import { scans } from '../lib/scans.svelte'
  import { hostCommand, inApp } from '@amp/api'

  interface Place { name: string, path: string, kind: string }
  interface Dir { name: string, path: string, songs: number | null, added: boolean }
  interface Listing { path: string | null, parent: string | null, places: Place[], dirs: Dir[], audio_here: number, truncated: boolean }

  interface Props {
    open: boolean, onclose: () => void, onadded?: () => void
    /** Pick mode: choose a folder for something else (the library home) instead of adding music. */
    onpick?: (path: string) => Promise<void>
    title?: string, label?: string, confirm?: string, note?: string
  }
  // On the Android app the folders are the phone's own storage, not drives like D:\.
  const android = inApp() && /Android/i.test(navigator.userAgent)
  const PHONE = '/storage/emulated/0'
  let { open, onclose, onadded, onpick, title = 'Add a music folder', label = android ? 'Folder on this phone' : 'Folder on this computer or server', confirm, note }: Props = $props()
  let path = $state('')
  let busy = $state(false)
  let error = $state('')

  let browsing = $state(false)
  let listing: Listing | null = $state(null)
  let loading = $state(false)
  let browseNote = $state('')

  // Adds the folder and closes straight away; the scan carries on in the background (see the chip).
  async function add() {
    const p = path.trim(); if (!p) return
    busy = true; error = ''
    try {
      if (onpick) { await onpick(p); path = ''; browsing = false; listing = null; onclose(); return }
      await scans.add(p)
      path = ''; browsing = false; listing = null; onadded?.(); onclose()
    } catch (e) { error = (e as Error).message } finally { busy = false }
  }

  async function go(to: string | null) {
    loading = true; browseNote = ''
    try {
      const got = await call<Listing>('library', 'browse', to ? { path: to } : {})
      if (!got.path && android) got.places = phonePlaces(got.places)
      listing = got
      if (got.path) path = got.path
    } catch (e) {
      const missing = e instanceof EngineError && (e.code === 'not_implemented' || e.code === 'bad_params' || (e.code === 'not_found' && !to))
      const blocked = e instanceof EngineError && (e.code === 'denied' || /permission|denied/i.test(e.message))
      browseNote = missing ? 'Browsing arrives with the next update. Type the path for now.'
        : blocked && android ? 'AMP Verse isn\'t allowed to read that folder yet. On the phone open Settings → Apps → AMP Verse → Permissions → Music and audio, choose Allow, then try again.'
        : blocked ? 'AMP Verse isn\'t allowed to read that folder.'
        : (e as Error).message
      if (missing) browsing = false
    } finally { loading = false }
  }
  // In the desktop and Android apps, Browse opens the system's own folder picker (File Explorer,
  // Finder, Android's "Use this folder") through the host command pick_folder (#93). Its answer
  // is a path the engine can read, or null if cancelled. In a browser (the server's web page,
  // a phone opening the server), or before the host has pick_folder, the in-page browser lists
  // the folders on the machine AMP Verse runs on.
  let native = $state(inApp())
  async function browse() {
    if (native) {
      try {
        const picked = await hostCommand<string | null>('pick_folder', { title: onpick ? title : 'Choose your music folder', start: path.trim() || null })
        if (picked) { path = picked; browsing = false; listing = null }
        return
      } catch { native = false }
    }
    browsing = true; void go(path.trim() || null)
  }

  // Find my music: the engine looks through the usual places and drives for folders full of
  // songs (library.find_music, #93) and lists them to add with one tap.
  interface Found { path: string, songs: number, added: boolean }
  let finding = $state(false)
  let found: Found[] | null = $state(null)
  async function find() {
    finding = true; found = null; browseNote = ''
    try { found = (await call<{ folders: Found[] }>('library', 'find_music')).folders }
    catch (e) {
      browseNote = e instanceof EngineError && e.code === 'not_implemented' ? 'Finding music by itself arrives with the next update. Use Browse for now.' : (e as Error).message
    } finally { finding = false }
  }
  async function addFound(f: Found) {
    try { await scans.add(f.path); f.added = true; found = [...(found ?? [])]; onadded?.() } catch (e) { error = (e as Error).message }
  }
  // The phone's usual music places. "/" itself can't be read by apps on Android, so it's left out.
  function phonePlaces(from: Place[]): Place[] {
    const mine = from.filter(p => p.path !== '/' && p.path.startsWith('/storage'))
    const want: Place[] = [
      { name: 'Music', path: `${PHONE}/Music`, kind: 'music' },
      { name: 'Downloads', path: `${PHONE}/Download`, kind: 'downloads' },
      { name: 'Phone storage', path: PHONE, kind: 'drive' },
    ]
    return [...mine, ...want.filter(w => !mine.some(m => m.path === w.path))]
  }
  const placeName = (pl: Place) => pl.kind === 'root' || pl.path === '/' ? 'Whole drive' : pl.name

  const icon = (kind: string) => ({ music: '♪', home: '⌂', desktop: '▭', downloads: '↓', drive: '⛁', network: '⇄', root: '/' } as Record<string, string>)[kind] ?? '▸'
  const count = (n: number | null) => n === null ? '' : n === 0 ? '' : n >= 999 ? '999+ songs' : `${n} song${n === 1 ? '' : 's'}`
  // Breadcrumbs from the current path: works for D:\Music\Hip Hop and /home/me/Music.
  const crumbs = $derived.by(() => {
    const p = listing?.path; if (!p) return [] as { name: string, path: string }[]
    const win = /^[A-Za-z]:\\/.test(p) || p.startsWith('\\\\')
    const sep = win ? '\\' : '/'
    const parts = p.split(sep).filter(Boolean)
    let acc = win ? '' : ''
    return parts.map((name, i) => {
      acc = win ? (i === 0 ? `${name}\\` : `${acc}${acc.endsWith('\\') ? '' : '\\'}${name}`) : `${acc}/${name}`
      return { name, path: acc }
    })
  })
</script>

<Dialog {open} {title} onclose={() => { browsing = false; onclose() }}>
  <label class="amp-help" for="folder-path">{label}</label>
  <div class="row">
    <input id="folder-path" class="amp-field" placeholder={android ? `${PHONE}/Music` : 'D:\\Music  or  /home/me/Music'} bind:value={path}
      onkeydown={e => e.key === 'Enter' && add()} />
    <button class="amp-btn" onclick={browse} aria-expanded={browsing}>Browse…</button>
  </div>
  {#if !onpick}
    <button class="amp-btn find" disabled={finding} onclick={find}>{finding ? 'Looking for music…' : 'Find my music'}</button>
    {#if found}
      <ul class="list found" aria-label="Folders with music">
        {#each found as f (f.path)}
          <li class="hit"><span class="nm">{f.path}</span><span class="sub">{f.songs >= 999 ? '999+' : f.songs} songs</span>
            {#if f.added}<span class="sub">In your library</span>{:else}<button class="amp-btn small" onclick={() => addFound(f)}>Add</button>{/if}</li>
        {:else}<li class="empty">No folders with music found. Use Browse to pick one.</li>{/each}
      </ul>
    {/if}
  {/if}

  {#if browsing}
    <div class="browser" aria-busy={loading}>
      <div class="crumbs">
        <button class="crumb" onclick={() => go(null)}>Places</button>
        {#each crumbs as c}<span aria-hidden="true">›</span><button class="crumb" onclick={() => go(c.path)}>{c.name}</button>{/each}
      </div>
      <ul class="list" aria-label="Folders">
        {#if listing && !listing.path}
          {#each listing.places as pl (pl.path)}
            <li><button onclick={() => go(pl.path)}><span class="ic" aria-hidden="true">{icon(pl.kind)}</span><span class="nm">{placeName(pl)}</span>{#if pl.path !== placeName(pl)}<span class="sub">{pl.path}</span>{/if}</button></li>
          {/each}
        {:else if listing}
          {#if listing.parent}<li><button onclick={() => go(listing!.parent)}><span class="ic" aria-hidden="true">↑</span><span class="nm">Up one level</span></button></li>{/if}
          {#each listing.dirs as d (d.path)}
            <li><button onclick={() => go(d.path)}><span class="ic" aria-hidden="true">▸</span><span class="nm">{d.name}</span>
              <span class="sub">{d.added ? 'In your library' : count(d.songs)}</span></button></li>
          {/each}
          {#if !listing.dirs.length}<li class="empty">No folders inside.</li>{/if}
          {#if listing.truncated}<li class="empty">Showing the first 2,000 folders. Type the rest of the path to go deeper.</li>{/if}
        {/if}
        {#if listing && !listing.path && !listing.places.length}<li class="empty">No places found. Type the folder's path above.</li>{/if}
        {#if loading && !listing}<li class="empty">Looking…</li>{/if}
      </ul>
      {#if listing?.path}
        <p class="amp-help here">{listing.audio_here ? `${listing.audio_here} song${listing.audio_here === 1 ? '' : 's'} in this folder, plus any in folders inside it.` : 'Songs in folders inside this one are included.'}</p>
      {/if}
    </div>
  {/if}
  {#if browseNote}<p class="amp-help" role="status">{browseNote}</p>{/if}

  <p class="amp-help">{note ?? 'AMP Verse reads the songs where they are. Nothing is copied or moved. The scan runs in the background, so you can add more folders straight away.'}</p>
  {#if error}<p class="amp-error">{error}</p>{/if}
  {#snippet actions()}
    <button class="amp-btn" onclick={() => { browsing = false; onclose() }}>Cancel</button>
    <button class="amp-btn primary" disabled={busy || !path.trim()} onclick={add}>{busy ? (onpick ? 'Saving…' : 'Adding…') : confirm ?? (browsing && listing?.path ? 'Add this folder and scan' : 'Add and scan')}</button>
  {/snippet}
</Dialog>

<style>
  .row { display: flex; gap: 8px; }
  .row input { flex: 1; min-width: 0; }
  .find { margin-top: 8px; }
  .found { margin-top: 8px; border: 1px solid var(--amp-border); border-radius: var(--amp-radius); background: var(--amp-field); }
  .hit { display: flex; align-items: center; gap: 10px; padding: 8px 10px; }
  .hit .nm { flex: 1; min-width: 0; overflow-wrap: anywhere; white-space: normal; }
  .hit .amp-btn { width: auto; flex: none; }
  .browser { margin-top: 10px; border: 1px solid var(--amp-border); border-radius: var(--amp-radius); background: var(--amp-field); overflow: hidden; }
  .crumbs { display: flex; flex-wrap: wrap; align-items: center; gap: 2px; padding: 6px 8px; border-bottom: 1px solid var(--amp-line); font-size: 13px; color: var(--amp-text-dim); }
  .crumb { border: 0; background: none; color: var(--amp-text-soft); font: 600 13px var(--amp-font); padding: 4px 6px; border-radius: var(--amp-radius-sm); cursor: pointer; }
  .crumb:hover { background: var(--amp-raised-low); color: var(--amp-text); }
  .list { list-style: none; margin: 0; padding: 4px; max-height: min(320px, 45vh); overflow: auto; }
  .list button { width: 100%; display: flex; align-items: center; gap: 10px; padding: 8px 10px; border: 0; border-radius: var(--amp-radius-sm); background: none; color: var(--amp-text); font: 14px var(--amp-font); text-align: left; cursor: pointer; }
  .list button:hover { background: var(--amp-raised-low); }
  .ic { width: 18px; flex: none; text-align: center; color: var(--amp-text-dim); }
  .nm { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .sub { flex: none; font-size: 12px; color: var(--amp-text-muted); max-width: 45%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .empty { padding: 10px; color: var(--amp-text-muted); font-size: 13px; }
  .here { margin: 0; padding: 6px 10px 8px; border-top: 1px solid var(--amp-line); }
</style>
