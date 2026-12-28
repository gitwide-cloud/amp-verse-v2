<script lang="ts">
  import { onMount } from 'svelte'
  import { Icon } from '@amp/kit'
  import { errorText, icq, type Album, type Directory, type Integrations } from './api'

  let { directory, configure, changed }: { directory: Directory, configure: boolean, changed: () => void } = $props()
  let settings = $state<Integrations>()
  let albums = $state<Album[]>([])
  let title = $state('')
  let url = $state('')
  let error = $state('')
  let status = $state('')
  let busy = $state(false)
  let more = $state(false)
  let remove = $state<number>()
  const providers = $derived([settings?.immich && 'Immich', settings?.google && 'Google Photos'].filter(Boolean).join(' or '))

  function link(album: Album) {
    try {
      const u = new URL(album.url)
      if (u.protocol !== 'https:' || u.username || u.password) return
      if (album.provider === 'immich' && settings?.immich && u.origin === settings.origin && u.pathname.startsWith('/share/')) return u.href
      if (album.provider === 'google' && settings?.google && ['photos.google.com', 'photos.app.goo.gl'].includes(u.host)) return u.href
    } catch { /* Skip invalid links from older hosts. */ }
  }

  const links = $derived(albums.map(album => ({ album, href: link(album) })))

  async function run(op: 'load' | 'save' | 'add' | 'remove' | 'more') {
    if (busy) return
    busy = true
    status = error = ''
    try {
      if (op === 'load') settings = await icq<Integrations>('integrations')
      if (op === 'save') {
        settings = await icq<Integrations>('integrations', settings)
        status = 'Integrations saved.'
        changed()
      }
      if (op === 'add') {
        await icq('album_add', { title, url })
        title = url = ''
        status = 'Album shared.'
      }
      if (op === 'remove') {
        await icq('album_remove', { id: remove })
        remove = undefined
        status = 'Link removed.'
      }
      if (!configure) {
        const after = op === 'more' ? albums.at(-1)?.id : 0
        const page = await icq<{ albums: Album[] }>('albums', { after })
        albums = after ? albums.concat(page.albums) : page.albums
        more = page.albums.length === 100
      }
    } catch (e) { error = errorText(e) }
    finally { busy = false }
  }

  onMount(() => { void run('load') })
</script>

{#if settings}
  {#if configure}
    <h3>Integrations</h3>
    <p>PhotoBooks opens shared albums at their source. Originals stay with the provider.</p>
    <form onsubmit={e => { e.preventDefault(); void run('save') }}>
      <label><input type="checkbox" bind:checked={settings.immich} /> Immich</label>
      {#if settings.immich}
        <label>Immich server <input class="amp-field" type="url" required placeholder="https://photos.example.org" bind:value={settings.origin} /></label>
      {/if}
      <label><input type="checkbox" bind:checked={settings.google} /> Google Photos</label>
      <label><input type="checkbox" bind:checked={settings.allow_share} /> Allow other adults to share albums</label>
      <button class="amp-btn primary" disabled={busy}>Save integrations</button>
    </form>
  {:else}
    <div class="row"><h3>Shared albums</h3><button class="amp-btn small" disabled={busy} onclick={() => run('load')}>Refresh</button></div>
    {#if providers}
      <p>Open an album in {providers}. Only adult profiles can see these links.</p>
      {#each links as { album, href } (album.id)}
        {#if href}
          <div class="album">
            <a {href} target="_blank" rel="noopener noreferrer">
              <Icon name="photos" size={36} />
              <span><b>{album.title} ↗</b><small>{album.provider === 'google' ? 'Google Photos' : 'Immich'}</small></span>
            </a>
            {#if directory.me.admin || directory.me.id === album.owner}
              {#if remove === album.id}
                <p>Remove this link for everyone? The original album will stay where it is.</p>
                <button class="amp-btn small danger" disabled={busy} onclick={() => run('remove')}>Remove link</button>
                <button class="amp-btn small" onclick={() => remove = undefined}>Cancel</button>
              {:else}
                <button class="amp-btn small" onclick={() => remove = album.id}>Remove…</button>
              {/if}
            {/if}
          </div>
        {/if}
      {:else}{#if !busy}<p>No shared albums yet.</p>{/if}{/each}
      {#if more}<button class="amp-btn" disabled={busy} onclick={() => run('more')}>More albums</button>{/if}
      {#if directory.me.admin || settings.allow_share}
        <h3>Share an album</h3>
        <p>Anyone who copies a link may be able to open it outside ICQ.</p>
        <form onsubmit={e => { e.preventDefault(); void run('add') }}>
          <label>Album title <input class="amp-field" required bind:value={title} maxlength="200" /></label>
          <label>Share link <input class="amp-field" type="url" required bind:value={url} placeholder="https://…" /></label>
          <button class="amp-btn primary" disabled={busy}>Share album</button>
        </form>
      {/if}
    {:else}
      <p>{directory.me.admin ? 'Enable Immich or Google Photos in Server Admin → Integrations.' : 'The server administrator has not enabled album links.'}</p>
    {/if}
  {/if}
{:else if busy}<p>Loading integrations…</p>{/if}
{#if status}<p role="status">{status}</p>{/if}
{#if error}<p role="alert">{error} <button class="amp-btn small" onclick={() => run('load')}>Refresh</button></p>{/if}

<style>
  h3 { font-size: 16px; }
  p, small { font-size: 14px; color: var(--amp-text-soft); line-height: 1.45; }
  form { display: grid; grid-template-columns: minmax(0, 1fr); gap: 14px; justify-items: start; }
  .amp-field, label { width: 100%; }
  .amp-field { margin-top: 4px; }
  .row, a { display: flex; align-items: center; gap: 10px; }
  .row { justify-content: space-between; flex-wrap: wrap; }
  .album { background: var(--amp-raised); margin-bottom: 12px; padding: 14px; border-radius: var(--amp-radius-md); }
  a { text-decoration: none; color: var(--amp-accent); padding: 8px 0; }
  small { display: block; }
  @media (max-width: 720px) { button, label, .amp-field { min-height: 48px; } }
</style>
