<script lang="ts">
  import { onMount } from 'svelte'
  import { Icon } from '@amp/kit'
  import { EngineError, listen } from '../lib/engine'
  import { errorText, icq, type Directory } from '../components/icq/api'
  import Profiles from '../components/icq/Profiles.svelte'
  import Workspace from '../components/icq/Workspace.svelte'

  import { roster } from '../lib/profiles'
  import { binding, forget, remember, restore, type Binding, type Panel, type Preview } from '../components/icq/preview'

  let directory = $state<Directory>()
  let cached = $state.raw<Preview>()
  let scope = $state.raw<Binding>()
  let error = $state('')
  let busy = $state(false)
  let generation = 0
  const visible = $derived(directory ?? cached?.directory)

  function save(panel?: Panel, friends?: string[]) {
    if (panel && cached) cached = { ...cached, panel }
    if (directory) remember(scope, directory, friends, panel)
  }

  async function refresh(enabled?: boolean) {
    const request = ++generation
    busy = true
    try {
      const result = enabled === undefined ? await icq<Directory>('directory') : await icq<Directory>('enable', { enabled })
      if (request !== generation) return
      if (scope && scope.me.id !== result.me.id) {
        forget(scope)
        cached = undefined
        directory = undefined
        error = 'Account changed. Refreshing ICQ…'
        return
      }
      directory = result
      remember(scope, result)
      if (!result.enabled) cached = undefined
      error = ''
    } catch (e) {
      if (request !== generation) return
      if (e instanceof EngineError && (e.code === 'denied' || e.missing)) {
        forget(scope)
        cached = undefined
      } else cached = restore(scope)
      directory = undefined
      error = errorText(e)
    } finally {
      if (request === generation) busy = false
    }
  }

  onMount(() => {
    let initial = true
    let fallback: ReturnType<typeof setTimeout> | undefined
    const unsubscribe = roster.subscribe(({rows}) => {
      const next = binding(rows)
      if (!initial && next?.key === scope?.key) {
        scope = next
        if (!directory) cached = restore(next)
        return
      }
      // Give the local mirror the first turn before starting a server call.
      // Unpaired and first-run clients must still be able to reach setup.
      clearTimeout(fallback)
      const waitForRoster = initial && !rows
      initial = false
      scope = next
      cached = restore(scope)
      directory = undefined
      error = ''
      if (waitForRoster) fallback = setTimeout(() => { if (!busy) void refresh() }, 150)
      else void refresh()
    })
    const resume = () => { if (!document.hidden && !busy) void refresh() }
    const timer = setInterval(resume, 15000)
    document.addEventListener('visibilitychange', resume)
    window.addEventListener('online', resume)
    const stop = listen(['icq.profiles', 'server.identity_changed', 'server.summary_changed'], event => {
      if (event.topic === 'server.identity_changed' || (event.data as {denied?:boolean})?.denied) {
        directory = undefined
        cached = undefined
        forget(scope)
      } else if (event.topic !== 'icq.profiles' && (busy || directory?.enabled)) return
      void refresh()
    })
    return () => {
      generation++
      clearTimeout(fallback)
      clearInterval(timer)
      stop()
      unsubscribe()
      document.removeEventListener('visibilitychange', resume)
      window.removeEventListener('online', resume)
    }
  })
</script>

{#if visible?.enabled}
  {#key JSON.stringify([scope?.key, visible.me.id, directory?.me.admin, visible.me.child, visible.host])}
    <Workspace directory={visible} preview={!directory} {cached} {save} connectionError={error} retry={() => refresh()} disable={() => refresh(false)} />
  {/key}
{:else}
  <div class="account-scroll">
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
    {#if !busy}<Profiles />{/if}
  </div>
{/if}

<style>
  .account-scroll { flex: 1; height: 100%; min-width: 0; overflow-y: auto; }
  .intro { padding: 24px; max-width: 560px; }
  h1 { display: flex; align-items: center; gap: 10px; }
  h1 :global(svg) { color: var(--amp-accent); }
  p { line-height: 1.5; }
</style>
