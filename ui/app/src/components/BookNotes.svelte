<script lang="ts">
  import Share from '../components/icq/Share.svelte'
  import { podcastMarks, savePodcastMark, type PodcastMark } from '../lib/podcastNotes'
  import { Dialog } from '@amp/kit'
  import { call } from '../lib/engine'
  import { clock, player } from '../lib/player.svelte'

  type Mark = { id: string, at: number, note: string, quote: string, created: number }
  let { bookId, seconds, onsave }: { bookId?: string, seconds?: number, onsave?: (mark: Mark) => void } = $props()
  const episode = $derived(!bookId && player.now?.kind === 'episode' && player.now.id === player.song ? player.now : null)
  const id = $derived(bookId ?? episode?.id ?? (player.song?.startsWith('book:') ? player.song.slice(5) : ''))
  let podcast = $state(false)
  let showId = $state<string>()
  let loading = $state(false)
  function capture() {
    source = id
    podcast = !!episode
    showId = episode?.showId
  }
  let source = $state('')
  let marks = $state<PodcastMark[]>([])
  let draft = $state<{ at: number, label: string, comment: string, original?: PodcastMark } | null>(null)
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
  function edit(mark?: PodcastMark) {
    if (!source) capture()
    const [label, ...rest] = (mark?.note ?? '').split('\n')
    draft = { at: mark?.at ?? Math.max(0, seconds ?? player.seconds), label, comment: rest.join('\n'), original: mark }
    error = ''
  }
  async function notes() {
    const current = ++request
    capture()
    loading = true
    marks = []
    error = ''
    try {
      const rows = podcast ? await podcastMarks(source, showId)
        : (await call<{ bookmarks: Mark[] }>('bookshelf', 'get', { id: source })).bookmarks
      if (request === current) marks = rows ?? []
    } catch (e) { if (request === current) error = (e as Error).message }
    finally { if (request === current) loading = false }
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
      if (podcast) await savePodcastMark(source, showId, at, note, original)
      else if (original) await call('bookshelf', 'update_bookmark', { id: source, bookmark: original.id, note })
      else {
        const mark = await call<Mark>('bookshelf', 'bookmark', { id: source, at, note })
        onsave?.(mark)
      }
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
      <Share kind="note" title={'Bookmark · ' + clock(mark.at)} text={mark.note || 'Bookmark'} />
    {:else}
      {#if loading}<p role="status">Loading notes…</p>{:else if !error}<p>No bookmarks yet.</p>{/if}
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
