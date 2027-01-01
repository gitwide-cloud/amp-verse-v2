<script lang="ts">
  import { onMount } from 'svelte'
  import { Icon } from '@amp/kit'
  import { listen } from '../lib/engine'
  import { errorText, icq, type Directory } from '../components/icq/api'
  import Profiles from '../components/icq/Profiles.svelte'
  import Workspace from '../components/icq/Workspace.svelte'

  let directory = $state<Directory>()
  let error = $state('')
  let busy = $state(false)
  let generation = 0

  async function refresh(enabled?: boolean) {
    const request = ++generation
    busy = true
    try {
      const result = enabled === undefined ? await icq<Directory>('directory') : await icq<Directory>('enable', { enabled })
      if (request !== generation) return
      if (JSON.stringify(directory) !== JSON.stringify(result)) directory = result
      error = ''
    } catch (e) {
      if (request !== generation) return
      directory = undefined
      error = errorText(e)
    } finally {
      if (request === generation) busy = false
    }
  }

  onMount(() => {
    void refresh()
    const timer = setInterval(() => { if (!document.hidden && !busy) void refresh() }, 15000)
    const stop = listen(['icq.profiles', 'server.summary_changed', 'server.identity_changed'], event => {
      if (event.topic === 'server.identity_changed') directory = undefined
      else if (busy || (event.topic === 'server.summary_changed' && directory?.enabled)) return
      void refresh()
    })
    return () => { clearInterval(timer); stop() }
  })
</script>

{#if directory?.enabled}
  {#key JSON.stringify([directory.me.id, directory.me.admin, directory.me.child, directory.host])}
    <Workspace {directory} disable={() => refresh(false)} />
  {/key}
{:else}
  <div class="intro">
    <h1><Icon name="icq" size={36} /> ICQ</h1>
    {#if error}
      <p role="alert">{error}</p>
      <p>New device? Pair in Remote, then choose or create your account below.</p>
      <button class="amp-btn primary" disabled={busy} onclick={() => refresh()}>Try again</button>
      <a class="amp-btn" href="#/remote">Open Remote</a>
    {:else if busy || !directory}
      <p role="status">Connecting to ICQ… <progress aria-label="Connecting to ICQ"></progress></p>
    {:else if directory.host && directory.me.admin && !directory.me.child}
      <p>Enable ICQ for profiles on this server. Chat history stays here. Child profiles need a parent’s approval for each new contact.</p>
      <button class="amp-btn primary" onclick={() => refresh(true)}>Enable ICQ</button>
    {:else}
      <p>ICQ is off. Ask the server administrator to enable it on the host.</p>
      <button class="amp-btn" onclick={() => refresh()}>Refresh</button>
    {/if}
  </div>
  <Profiles />
{/if}

<style>
  .intro { padding: 24px; overflow: auto; max-width: 560px; }
  h1 { display: flex; align-items: center; gap: 10px; }
  h1 :global(svg) { color: var(--amp-accent); }
  p { line-height: 1.5; }
</style>
