<script lang="ts">
  import { onMount } from 'svelte'
  import { call } from '../../lib/engine'

  let { settings = false }: { settings?: boolean } = $props()
  type Profile = {
    id: string, name: string, me: boolean, child: boolean, has_password: boolean,
    parents?: string[], max_rating?: string, allow_unrated?: boolean
  }
  let profiles = $state<Profile[]>([])
  let canManage = $state(false)
  let canCreate = $state(false)
  let selected = $state('')
  let current = $derived(profiles.find(p => p.me))
  let target = $derived(profiles.find(p => p.id === selected))
  let busy = $state(false)
  let message = $state('')
  let name = $state('')
  let password = $state('')
  let child = $state(false)
  let rating = $state('all')
  let unrated = $state(false)
  let parents = $state<string[]>([])

  function select(id: string) {
    selected = id
    password = ''
    message = ''
    rating = target?.max_rating ?? 'all'
    unrated = target?.allow_unrated ?? false
    parents = [...(target?.parents ?? [])]
  }
  async function load(id = '') {
    const rights = await call<{manage_children: boolean, create: boolean}>('remote','profile_capabilities')
    canManage = rights.manage_children
    canCreate = rights.create
    if (settings && !canCreate) return
    profiles = await call<Profile[]>('remote','profiles')
    select(id || current?.id || '')
  }
  async function save(action: 'create'|'link'|'password'|'limits'|'reload') {
    if (busy) return
    busy = true
    message = ''
    try {
      if (action === 'reload') { await load(); return }
      if (action === 'create') {
        const result = await call<{id:string}>('remote','profile_create',{ name: name.trim(), child: canManage && child })
        name = ''
        child = false
        await load(result.id)
        message = 'Profile created.'
      } else if (action === 'password') {
        await call('remote','profile_set_password',{profile:selected,password})
        await load(selected)
        message = 'Profile password saved.'
      } else if (action === 'link') {
        await call('remote','profile_link',{ profile: selected, password: password || undefined })
        await load()
        try {
          await call('server','renew_access')
          message = 'Linked. Syncing your library.'
        } catch { message = 'Linked. Tap Sync to refresh your library.' }
      } else {
        await call('remote','profile_set_limits',{profile:selected,max_rating:rating,allow_unrated:unrated})
        try { await call('remote','profile_set_parents',{profile:selected,parents}) }
        catch { message = 'Limits saved. Parent changes failed. Refresh and try again.'; return }
        await load(selected)
        message = 'Limits and parents saved.'
      }
    } catch (e) { message = e instanceof Error ? e.message : 'Could not load household profiles.' }
    finally { password = ''; busy = false }
  }
  onMount(() => { void save('reload') })
</script>

{#if !settings || canCreate}
  <section class="panel household" aria-label="Household profiles">
    <h2>{settings ? 'Household profiles' : 'Who uses this device?'}</h2>
    {#if !settings && current}
      <p>Linked to {current.name}</p>
    {:else if profiles.length}
      <label>Profile
        <select disabled={busy} value={selected} onchange={e => select(e.currentTarget.value)}>
          <option value="">Choose a profile</option>
          {#each profiles as p}<option value={p.id}>{p.name}</option>{/each}
        </select>
      </label>
      {#if target && !settings}
        <form onsubmit={e => {e.preventDefault(); void save('link')}}>
          {#if target.has_password}
            <label>Profile password<input type="password" autocomplete="current-password" bind:value={password} /></label>
          {/if}
          <button class="amp-btn primary" disabled={busy}>Link this device</button>
        </form>
      {:else if target?.child && canManage}
        <label>Highest rating
          <select bind:value={rating}>
            <option value="all">All ages</option><option value="teen">Teen</option>
            <option value="explicit">Explicit</option><option value="adult">Adult</option>
          </select>
        </label>
        <label><input type="checkbox" bind:checked={unrated} /> Allow unrated items</label>
        <fieldset><legend>Parents who can view private activity</legend>
          {#each profiles.filter(p => !p.child) as adult}
            <label><input type="checkbox" bind:group={parents} value={adult.id} /> {adult.name}</label>
          {/each}
        </fieldset>
        <button class="amp-btn primary" disabled={busy} onclick={() => save('limits')}>Save limits and parents</button>
      {/if}
    {:else if !settings && !busy && !message}
      <p>Create a profile in Settings on the server, then refresh here.</p>
    {/if}
    {#if settings && target}
      <form onsubmit={e => {e.preventDefault(); void save('password')}}>
        {#if !target.has_password && !target.child}
          <p>Any newly paired device can link to this adult profile. Set a password to protect it.</p>
        {/if}
        <label>New profile password<input type="password" autocomplete="new-password" required minlength="6" bind:value={password} /></label>
        <button class="amp-btn" disabled={busy || !password}>Save profile password</button>
      </form>
    {/if}
    {#if settings}
      <form onsubmit={e => {e.preventDefault(); void save('create')}}>
        <label>New profile name<input bind:value={name} required maxlength="64" /></label>
        {#if canManage}
          <label><input type="checkbox" bind:checked={child} /> Child profile</label>
          {#if child}<p>Starts with all ages only. Unrated items are hidden.</p>{/if}
        {/if}
        <button class="amp-btn primary" disabled={busy || !name.trim()}>Create profile</button>
      </form>
    {/if}
    <button class="amp-btn small" disabled={busy} onclick={() => save('reload')}>Refresh profiles</button>
    <p role="status">{message}</p>
  </section>
{/if}

<style>
  .household, form, fieldset { display: grid; gap: 12px; min-width: 0; }
  .household { padding: 16px; }
  fieldset { border: 1px solid var(--amp-line); border-radius: 10px; }
  label { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; }
  select, input:not([type=checkbox]) { flex: 1; min-width: 0; padding: 10px; color: inherit; background: var(--amp-panel); border: 1px solid var(--amp-line); border-radius: 8px; font: inherit; }
  p, h2 { margin: 0; }
  p:empty { display: none; }
</style>
