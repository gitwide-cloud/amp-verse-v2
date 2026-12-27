<script lang="ts">
  import { Dialog } from '@amp/kit'
  import { call } from '../lib/engine'
  import { clock, player } from '../lib/player.svelte'

  type Mark = { id: string, at: number, note: string, quote: string, created: number }
  let { bookId, seconds, onsave }: { bookId?: string, seconds?: number, onsave?: (mark: Mark) => void } = $props()
  const id = $derived(bookId ?? (player.song?.startsWith('book:') ? player.song.slice(5) : ''))
  let source = $state('')
  let marks = $state<Mark[]>([])
  let draft = $state<{ at: number, label: string, comment: string, original?: Mark } | null>(null)
  let busy = $state(false)
  let error = $state('')
  let request = 0
  function close() {
    if (busy) return
    request++
    source = ''
    draft = null
    error = ''
  }
  function edit(mark?: Mark) {
    source = source || id
    const [label, ...rest] = (mark?.note ?? '').split('\n')
    draft = { at: mark?.at ?? Math.max(0, seconds ?? player.seconds), label, comment: rest.join('\n'), original: mark }
    error = ''
  }
  async function notes() {
    const current = ++request
    source = id
    marks = []
    error = ''
    try {
      const data = await call<{ bookmarks: Mark[] }>('bookshelf', 'get', { id })
      if (request === current) marks = data.bookmarks ?? []
    } catch (e) { if (request === current) error = (e as Error).message }
  }
  async function save() {
    if (!draft || busy) return
    // Keep one portable note for older clients and exports. First line is the label.
    const note = draft.label.trim() + (draft.comment.trim() ? '\n' + draft.comment.trim() : '')
    if (new TextEncoder().encode(note).length > 4096) { error = 'Shorten this note to fit the 4 KB sync limit.'; return }
    busy = true
    error = ''
    try {
      const { original, at } = draft
      if (original) await call('bookshelf', 'update_bookmark', { id: source, bookmark: original.id, note })
      const mark = original ? { ...original, note } : await call<Mark>('bookshelf', 'bookmark', { id: source, at, note })
      onsave?.(mark)
      source = ''
      draft = null
    } catch (e) { error = (e as Error).message }
    finally { busy = false }
  }
</script>

{#if id}
  <div class="book-tools">
    {#if !bookId}<button class="amp-btn small" onclick={notes}>Notes</button>{/if}
    <button class="amp-btn small" onclick={() => edit()}>Bookmark</button>
  </div>
{/if}
<Dialog open={!!source} title={draft ? 'Bookmark at ' + clock(draft.at) : 'Notes'} onclose={close}>
  {#if draft}
    <label>Bookmark label<input class="amp-field" bind:value={draft.label} placeholder="What should you remember?" /></label>
    <details open={!!draft.original?.note?.includes('\n')}>
      <summary>Comment</summary>
      <textarea class="amp-field" aria-label="Comment" rows="6" bind:value={draft.comment} placeholder="Write your notes here"></textarea>
    </details>
  {:else}
    {#each marks as mark (mark.id)}
      <button class="entry" onclick={() => edit(mark)}>{clock(mark.at)} · {mark.note?.split('\n')[0] || 'Bookmark'}</button>
    {:else}
      {#if !error}<p>No bookmarks yet.</p>{/if}
    {/each}
  {/if}
  {#if error}<p role="alert">{error}</p>{/if}
  {#snippet actions()}
    <button class="amp-btn" disabled={busy} onclick={close}>{draft ? 'Cancel' : 'Close'}</button>
    {#if draft}<button class="amp-btn primary" disabled={busy} onclick={save}>Save</button>{/if}
  {/snippet}
</Dialog>
<style>
  .book-tools { display: flex; gap: 6px; flex-wrap: wrap; }
  .entry { text-align: left; padding: 10px; background: var(--amp-raised); color: var(--amp-text); border: none; overflow-wrap: anywhere; cursor: pointer; }
  summary { padding: 8px 0; cursor: pointer; }
  textarea.amp-field { height: auto; resize: vertical; }
</style>
