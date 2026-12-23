<script lang="ts">
  // Crate settings (issue 129): how many times each song may play, and when plays reset.
  import { Dialog } from '@amp/kit'
  import { call } from '../lib/engine'

  export type AutoReset = 'Off' | 'WhenFinished' | 'NextDay'
  let { open, id, limit, reset, onclose }: {
    open: boolean, id: string, limit: number, reset: AutoReset, onclose: () => void,
  } = $props()

  let playLimit = $state(1)
  let autoReset: AutoReset = $state('Off')
  let busy = $state(false)
  let problem = $state('')
  $effect(() => { if (open) { playLimit = limit; autoReset = reset; problem = '' } })

  async function save() {
    busy = true; problem = ''
    try { await call('playlists', 'crate_settings', { id, play_limit: Math.min(99, Math.max(1, Math.round(playLimit))), auto_reset: autoReset }); onclose() }
    catch (e) { problem = /unknown|method/i.test((e as Error).message) ? 'Crate settings come with the next Playlists update.' : (e as Error).message }
    finally { busy = false }
  }
</script>

<Dialog {open} title="Crate settings" {onclose}>
  <div class="cs">
    <label class="amp-help" for="cr-limit">Each song can play</label>
    <div class="row"><input id="cr-limit" class="amp-field" type="number" min="1" max="99" bind:value={playLimit} /> <span>{playLimit === 1 ? 'time' : 'times'}</span></div>
    <p class="amp-help">When every song has played that many times, the crate stops.</p>
    <span class="amp-label">Reset plays</span>
    <div class="opts" role="radiogroup" aria-label="Reset plays">
      <label><input type="radio" name="cr-reset" value="Off" bind:group={autoReset} /> Only when I press Reset plays</label>
      <label><input type="radio" name="cr-reset" value="WhenFinished" bind:group={autoReset} /> When the crate finishes</label>
      <label><input type="radio" name="cr-reset" value="NextDay" bind:group={autoReset} /> Every day</label>
    </div>
    {#if problem}<p class="amp-error">{problem}</p>{/if}
  </div>
  {#snippet actions()}
    <button class="amp-btn" onclick={onclose}>Cancel</button>
    <button class="amp-btn primary" disabled={busy} onclick={save}>Save</button>
  {/snippet}
</Dialog>

<style>
  .cs { display: flex; flex-direction: column; gap: 8px; min-width: min(380px, 80vw); }
  .row { display: flex; align-items: center; gap: 8px; }
  .row input { width: 80px; }
  .opts { display: flex; flex-direction: column; gap: 8px; }
  .opts label { display: flex; gap: 8px; align-items: center; }
</style>
