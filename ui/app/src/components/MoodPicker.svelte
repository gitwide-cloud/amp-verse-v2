<script lang="ts">
  import { moods, pickMood, addMood, shareMood } from '../lib/moods'

  let { onchange }: { onchange?: () => void } = $props()
  let creating = $state(false)
  let name = $state('')
  let error = $state('')
  function select(value: string) {
    const mood = $moods.options[Number(value)]
    pickMood(mood?.name ?? '', mood?.owner)
    creating = false
    onchange?.()
  }
  function create(e: SubmitEvent) {
    e.preventDefault()
    error = addMood(name)
    if (!error) {
      creating = false
      name = ''
      onchange?.()
    }
  }
</script>

<div class="mood">
  <label>Mood
    <select value={$moods.active ? $moods.options.indexOf($moods.active) : -1} onchange={e => select(e.currentTarget.value)}>
      <option value={-1}>Default</option>
      {#each $moods.options as m, i}<option value={i}>{m.label}</option>{/each}
    </select>
  </label>
  <button class="amp-btn small" aria-expanded={creating} onclick={() => { creating = !creating; error = '' }}>{creating ? 'Cancel' : '+ Mood'}</button>
  {#if creating}
    <form onsubmit={create}>
      <input aria-label="New mood name" placeholder="Sing along" maxlength="40" bind:value={name} />
      <button class="amp-btn small primary" disabled={!name.trim()}>Create</button>
    </form>
    {#if error}<small role="alert">{error}</small>{/if}
  {:else if $moods.active}
    {#if $moods.active.owner === $moods.me}
      <small>Skipped songs move later next time you load a mix or list.</small>
      {#if $moods.me}
        <label class="share"><input type="checkbox" checked={$moods.active.shared} onchange={e => shareMood(e.currentTarget.checked)} /> Share mood and skipped song IDs with paired profiles</label>
      {/if}
    {:else}
      <small>Shared mood · Your skips stay private.</small>
    {/if}
  {/if}
  {#if $moods.pending}<small role="status">Mood sync pending</small>{/if}
</div>

<style>
  .mood, label, form { display:flex; align-items:center; gap:8px; min-width:0 }
  .mood { flex-wrap:wrap }
  label, input:not([type=checkbox]), select { flex:1; min-width:0 }
  form, .share, small { flex-basis:100%; font-size:13px; color:var(--amp-text-muted) }
  input:not([type=checkbox]), select { background:var(--amp-panel); color:var(--amp-text); border:1px solid var(--amp-line); border-radius:8px; padding:8px; min-height:44px }
</style>
