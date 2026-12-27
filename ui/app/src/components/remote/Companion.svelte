<script lang="ts">
  import { call } from '../../lib/engine'
  import Toggle from '../Toggle.svelte'

  type Setup = { host: true, endpoint: string, certificate: string, local: boolean, controllers: { device: string, on: boolean }[] }
    | { host: false, device: string, accept: boolean }
  const download = 'https://github.com/gitwide-cloud/amp-verse-v2/releases/download/v2.0.0-alpha.58/ampverse-core-2.0.0-alpha.58.tgz'
  let setup = $state<Setup>()
  let busy = $state(false)
  let note = $state('')
  let key = $state('')

  async function update(method?: string, params?: object) {
    if (busy) return
    busy = true
    note = ''
    try {
      if (method) {
        await call('server', method, params)
        key = ''
      }
      setup = await call<Setup>('server', 'companion_status')
    } catch (error) {
      note = error instanceof Error ? error.message : 'Could not confirm Companion settings. Refresh to try again.'
    } finally { busy = false }
  }
</script>

<details ontoggle={event => { if (event.currentTarget.open) void update() }}>
  <summary>Bitfocus Companion</summary>
  <div class="body">
    <p>Control playback, DJ decks and guest sessions from Companion buttons.</p>
    <a class="amp-btn" href={download} target="_blank" rel="noreferrer noopener">Download AMP Verse module (.tgz)</a>
    {#if setup?.host}
      {#each setup.controllers as controller (controller.device)}
        <div class="row">
          <span>Controller {controller.device.slice(0, 12)}</span>
          <Toggle label={'Allow controller ' + controller.device.slice(0, 12)} on={controller.on} disabled={busy} onchange={on => update('allow_companion', {device:controller.device,on})} />
        </div>
      {/each}
      <p>In Companion, open Modules, import the package and add the AMP Verse connection. Copy these values into the connection and select a dedicated private Ed25519 PEM key on the controller.</p>
      {#if setup.local}<p>Only a controller on this computer can connect. For a separate controller, enable network access in server settings and refresh.</p>{/if}
      <label>Server URL<input class="amp-field" readonly value={setup.endpoint} onclick={e => e.currentTarget.select()} /></label>
      <label>Pinned server certificate<input class="amp-field" readonly value={setup.certificate} onclick={e => e.currentTarget.select()} /></label>
      <label>Public pairing key from Companion’s amp_pairing_key variable
        <input class="amp-field" autocomplete="off" spellcheck="false" maxlength="44" placeholder="Paste the public key only" bind:value={key} />
      </label>
      <button class="amp-btn primary" disabled={busy || !/^[A-Za-z0-9+/]{43}=$/.test(key.trim())} onclick={() => update('pair_companion', {device_key:key.trim()})}>Pair and allow control</button>
    {:else if setup}
      <p>Pair the module on your server in Remote. Turn this on to let its authorized controllers send commands to this desktop.</p>
      <div class="row">Accept Companion commands<Toggle label="Accept Companion commands" on={setup.accept} disabled={busy} onchange={on => update('accept_commands', {on})} /></div>
      {#if setup.accept}<label>Target device ID<input class="amp-field" readonly value={setup.device} onclick={e => e.currentTarget.select()} /></label>{/if}
    {/if}
    {#if busy}<p role="status">Checking Companion settings…</p>{/if}
    {#if note}<p role="alert">{note}</p>{/if}
    <button class="amp-btn small" disabled={busy} onclick={() => update()}>Refresh</button>
  </div>
</details>

<style>
  details { border: 1px solid var(--amp-line); background: var(--amp-raised-low); border-radius: var(--amp-radius-md); padding: 14px; }
  summary { cursor: pointer; font-weight: 700; }
  .body, label { display: grid; gap: 10px; min-width: 0; }
  .body { margin-top: 12px; grid-template-columns: minmax(0, 1fr); }
  .row { display: flex; gap: 12px; align-items: center; justify-content: space-between; }
  .amp-field { min-width: 0; width: 100%; }
  p { margin: 0; color: var(--amp-text-soft); }
  [role="alert"] { color: var(--amp-danger); }
  .amp-btn { justify-self: start; text-decoration: none; }
</style>
