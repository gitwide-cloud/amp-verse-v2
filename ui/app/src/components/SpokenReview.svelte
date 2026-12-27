<script lang="ts">
  import { onMount } from 'svelte'
  import { call } from '../lib/engine'

  type Review = { total: number, items: { id: string, title: string, path: string, kind: string }[] }
  let review = $state<Review>()
  let offset = $state(0)
  let problem = $state('')
  let pending = $state(false)
  async function load(start: number) {
    pending = true
    problem = ''
    try {
      review = await call<Review>('library', 'spoken_review', { offset: start })
      offset = start
    } catch (e) { problem = (e as Error).message }
    finally { pending = false }
  }
  onMount(() => { void load(0) })
</script>

<section aria-label="Sorter review">
  <h2>Spoken audio to review{review ? ' · ' + review.total : ''}</h2>
  {#if problem}<p role="alert">{problem}</p>
  {:else if review?.total}
    <p class="amp-help">These files look like spoken audio outside your Bookshelf folders. Music skips them. Check the paths before adding a folder to Bookshelf. No files were moved.</p>
    {#each review.items as item (item.id)}
      <p><strong>{item.title}</strong> · {item.kind}<br /><span class="amp-help">{item.path}</span></p>
    {/each}
    {#if offset}<button class="amp-btn small" disabled={pending} onclick={() => load(offset - 50)}>Previous</button>{/if}
    {#if offset + review.items.length < review.total}<button class="amp-btn small" disabled={pending} onclick={() => load(offset + 50)}>Next</button>{/if}
  {:else if review}<p>No spoken audio flagged in music folders.</p>{/if}
  <button class="amp-btn small" disabled={pending} onclick={() => load(0)}>{pending ? 'Checking…' : 'Refresh review'}</button>
</section>

<style>
  section { overflow-wrap: anywhere; }
  h2 { font-size: 18px; }
</style>
