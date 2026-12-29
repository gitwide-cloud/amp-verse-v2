<script lang="ts">
  import { onMount } from 'svelte'
  import { Dialog } from '@amp/kit'
  import { call } from '../../lib/engine'
  import type { SongInfo } from '../../lib/songs'
  type Choice = { song: SongInfo & { on: string[], album?: string, path: string, size: number }, reason: string }
  let { current, close, choose }: { current: SongInfo, close: () => void, choose: (id: string) => void } = $props()
  let choices = $state<Choice[]>([])
  let message = $state('Checking your library…')
  onMount(() => {
    void call<Choice[]>('library', 'song_versions', {id:current.id}).then(result => {
      choices = result
      message = result.length ? '' : 'No other versions found. Genius analysis can find recordings with different names.'
    }).catch(e => message = e.message)
  })
</script>
<Dialog open title="Choose a version" onclose={close}>
  <p>Current · {current.title} {current.artist}</p>
  {#if message}<p role="status">{message}</p>{/if}
  {#each choices as {song,reason} (song.id)}
    <button class="amp-btn choice" onclick={() => choose(song.id)}>
      <strong>{song.title}</strong>
      <span>{[song.artist,song.album,...song.on].filter(Boolean).join(' · ')}</span>
      <small>{song.path}{song.size ? ' · ' + (song.size / 1e6).toFixed(1) + ' MB' : ''}</small>
      <small>{reason}</small>
    </button>
  {/each}
  {#snippet actions()}<button class="amp-btn" onclick={close}>Keep current</button>{/snippet}
</Dialog>
<style>
  .choice { display:grid; width:100%; text-align:left; justify-items:start; justify-content:stretch; margin:8px 0; padding:12px; height:auto; white-space:normal; overflow-wrap:anywhere; }
  small:last-child { color:var(--amp-accent); }
</style>
