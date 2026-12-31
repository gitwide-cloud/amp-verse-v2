<script lang="ts" module>
  import type { MenuItem } from '@amp/kit'
  import type { Song, Tags } from '@amp/api/library'

  let selected = $state('')
  export const edits = $state({ revision: 0, focused: '' })
  export function editSongItems(id: string): MenuItem[] {
    if (!id || id.startsWith('server:')) return []
    return [{ label: 'Quick edit…', onselect: () => { selected = id } }]
  }
</script>

<script lang="ts">
  import { onMount } from 'svelte'
  import { Dialog } from '@amp/kit'
  import { call } from '../lib/engine'
  import { forget } from '../lib/songs'
  import { player } from '../lib/player.svelte'

  const fields = ['title', 'artist', 'album', 'genre', 'year', 'track'] as const
  let advanced = $state(false)
  const quick = ['title', 'artist', 'album'] as const
  const prefix = '#/library/songs/edit/'
  function followLink() {
    if (busy) return
    const encoded = location.hash.startsWith(prefix) ? location.hash.slice(prefix.length) : ''
    if (!encoded) {
      if (advanced) { selected = ''; advanced = false; edits.focused = '' }
      return
    }
    let id: string
    try { id = decodeURIComponent(encoded) } catch { return }
    if (!id || id.startsWith('server:')) return
    advanced = true
    edits.focused = id
    selected = id
  }
  onMount(followLink)
  function close() {
    if (busy) return
    selected = ''
    edits.focused = ''
    if (advanced && location.hash.startsWith(prefix)) history.replaceState(history.state, '', '#/library/songs')
    advanced = false
  }
  let song = $state<Song | null>(null)
  let draft = $state<Tags>({})
  let filename = $state('')
  let busy = $state(false)
  let error = $state('')
  const original = $derived(song?.path.split(/[\\/]/).pop() ?? '')
  const renamed = $derived(filename.trim() !== original)
  const extension = $derived(original.match(/\.[^.]+$/)?.[0] ?? '')
  const stem = $derived([draft.artist?.trim(), draft.title?.trim() || song?.title?.trim()]
    .filter(Boolean).join(' - ').replace(/[<>:"\/\\|?*]/g, ' ').replace(/\s+/g, ' ').replace(/[. ]+$/, '').trim())
  const suggestion = $derived(stem && extension ? stem + extension : '')
  const invalid = $derived(renamed && (!filename.trim() || /[\\/]/.test(filename)
    || !filename.trim().endsWith(extension) || filename.trim() === extension))
  const changes = $derived.by(() => {
    const tags: Tags = {}
    for (const key of fields) {
      const value = draft[key]?.trim() || null
      if (value !== (song?.tags[key]?.trim() || null)) tags[key] = value
    }
    if ((draft.rating ?? null) !== (song?.tags.rating ?? null)) tags.rating = draft.rating ?? null
    return tags
  })

  $effect(() => {
    const id = selected
    song = null
    error = ''
    if (!id) return
    let live = true
    call<Song>('library', 'song', { id }).then(s => {
      if (!live) return
      song = s
      draft = { ...s.tags }
      filename = s.path.split(/[\\/]/).pop() ?? ''
    }).catch(e => { if (live) error = (e as Error).message })
    return () => { live = false }
  })

  const stopNeeded = $derived(renamed && player.song === selected && player.status !== 'stopped')
  async function save(stop: boolean, tagsOnly = false) {
    if (busy || !song || song.id !== selected || (tagsOnly ? stop || !Object.keys(changes).length : invalid || stop !== stopNeeded)) return
    const id = selected
    busy = true
    error = ''
    try {
      if (stop) {
        const stopped = await call<boolean | null>('player', 'stop', { song: id })
        if (stopped === false) throw new Error('Playback changed. Check the song before trying again.')
      }
      await call('library', 'set_tags', { id, tags: changes, ...(renamed && !tagsOnly ? { filename: filename.trim() } : {}) })
      forget(id)
      player.forgetSong(id)
      busy = false
      close()
      edits.revision++
    } catch (e) { error = (e as Error).message || 'Could not save your changes.' }
    finally { busy = false }
  }
</script>

<svelte:window onhashchange={followLink} />
<Dialog open={!!selected} title={advanced ? 'Edit song in Library' : 'Quick edit'} onclose={close}>
  {#if song}
    <p class="amp-help">Tags are saved in your AMP Verse library only.</p>
    {#if advanced}<strong>{song.title}</strong><span class="amp-help path">{song.path}</span>{/if}
    {#each (advanced ? fields : quick) as key}
      <label>{key[0].toUpperCase() + key.slice(1)}
        <input class="amp-field" disabled={busy} bind:value={draft[key]} placeholder={key === 'title' ? song.title : ''} />
      </label>
    {/each}
    {#if advanced}
      <label>Star rating
        <select class="amp-field" disabled={busy} bind:value={draft.rating}>
          <option value={null}>No rating</option>
          {#each [0, 1, 2, 3, 4, 5] as n}<option value={n}>{n} / 5</option>{/each}
        </select>
      </label>
    {/if}
    <label>Filename<input class="amp-field" disabled={busy} bind:value={filename} aria-invalid={invalid} /></label>
    {#if suggestion && suggestion !== filename}
      <button class="amp-btn small" disabled={busy} onclick={() => filename = suggestion}>Use artist and title</button>
    {/if}
    {#if renamed}<button class="amp-btn small" disabled={busy} onclick={() => filename = original}>Reset filename</button>{/if}
    <p class="amp-help">Tag edits are saved in AMP's library. Saving a new filename also renames the audio file.</p>
    {#if invalid}<span class="amp-error" role="alert">Use a filename without folders and keep the {extension} extension.</span>
    {:else if stopNeeded}<span class="amp-help">Renaming this file stops the current song. If the rename fails, playback stays stopped.</span>
    {/if}
  {:else if !error}
    <p role="status">Loading song…</p>
  {/if}
  {#if error}<p class="amp-error" role="alert">{error}</p>{/if}
  {#snippet actions()}
    {#if !advanced && song}
      <button class="amp-btn" disabled={busy} onclick={() => (location.hash = prefix + encodeURIComponent(selected))}>Advanced</button>
    {/if}
    <button class="amp-btn" disabled={busy} onclick={close}>Cancel</button>
    {#if renamed && Object.keys(changes).length}
      <button class="amp-btn" disabled={busy} onclick={() => save(false, true)}>Save tags only</button>
    {/if}
    {#if stopNeeded}
      <button class="amp-btn primary" disabled={busy || !song || invalid} onclick={() => save(true)}>{busy ? 'Saving…' : 'Stop and rename'}</button>
    {:else}
      <button class="amp-btn primary" disabled={busy || !song || invalid || (!renamed && !Object.keys(changes).length)} onclick={() => save(false)}>{busy ? 'Saving…' : 'Save'}</button>
    {/if}
  {/snippet}
</Dialog>

<style>
  .path { overflow-wrap: anywhere; }
  label { display: grid; gap: 4px; font-weight: 600; }
  input { width: 100%; min-width: 0; }
</style>
