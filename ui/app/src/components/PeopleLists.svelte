<script lang="ts">
  import Share from '../components/icq/Share.svelte'
  import { player } from '../lib/player.svelte'
  // Playlists › People (issue 301, "AMP Verse Library mockup"): the other profiles at home and their playlists and
  // crates. Public ones can be played or copied. Unlisted ones show only their name with a Request button.
  // Private ones don't appear. Hidden on servers without profiles.
  import { onMount } from 'svelte'
  import { dj } from '../lib/dj.svelte'
  import { Chip } from '@amp/kit'
  import { call, EngineError } from '../lib/engine'

  interface Profile { devices?: { id: string, name: string }[], id: string, name: string, color?: string, avatar?: { kind: string, emoji?: string }, this_device?: boolean, me?: boolean, visibility?: string, can_view?: boolean, why?: string | null }
  interface Item { device?: string, id: string, name: string, kind: string, count?: number, can_copy?: boolean, requested?: string | boolean | null, visibility?: string }

  let { canDj = false, onopened, location = $bindable('all'), query = '' }: { canDj?: boolean, onopened?: () => void, location?: string, query?: string } = $props()
  let own: Profile | undefined = $state()
  let serverName = $state('Server backups')
  let open = $state<Profile | null>(null)
  let items: Item[] = $state([])
  let ticket = 0
  const backups = $derived(location !== 'all' && location !== 'local')
  const visible = $derived((backups || (own && open?.id === own.id)) ? items.filter(i =>
    (location === 'all' || location === 'server' || i.device === location) && i.name.toLowerCase().includes(query.trim().toLowerCase())
  ) : items)
  let msg = $state('')
  const say = (t: string) => { msg = t; setTimeout(() => { if (msg === t) msg = '' }, 6000) }

  let people: Profile[] = $state([])
  let loading = $state(false)
  let note = $state('')
  let busy: string | null = $state(null)

  import { roster, refreshProfiles } from '../lib/profiles'
  let added = $state(new Set<string>())
  onMount(() => {
    const stop = roster.subscribe(snapshot => {
      const profiles = snapshot.rows ?? []
      const previous = own?.id
      own = profiles.find(p => p.this_device || p.me)
      people = profiles.filter(p => !(p.this_device || p.me))
      if (!snapshot.rows || own?.id !== previous || (open && !profiles.some(p => p.id === open?.id))) {
        ticket++
        open = null
        items = []
        serverName = 'Server backups'
        if (own && location !== 'local') void show(own)
        if (own) void call<{ name?: string, paired?: boolean }>('server', 'remote_status')
          .then(s => { if (s?.paired && s.name) serverName = s.name }).catch(() => {})
      } else if (open && !loading && !snapshot.error) void show(open, true)
    })
    return () => { ticket++; stop() }
  })

  const letter = (p: Profile) => p.avatar?.kind === 'emoji' && p.avatar.emoji ? p.avatar.emoji : (p.name.trim()[0] ?? '?').toUpperCase()
  const unlisted = (i: Item) => i.can_copy === undefined && i.requested !== undefined
  const requested = (i: Item) => i.requested === true || i.requested === 'pending'

  function choose(value: string) {
    location = value
    ticket++
    open = null
    if (value !== 'local' && own) void show(own)
  }
  async function show(p: Profile, refresh = false) {
    const current = ++ticket
    if (!refresh && open?.id === p.id) { open = null; return }
    if (!refresh) { items = []; added = new Set() }
    open = p; note = ''; loading = true
    try {
      for (const fresh of refresh ? [true] : [false, true]) {
        const result = await call<Item[]>('remote', 'share_items', { from_profile: p.id, refresh: fresh })
        if (current !== ticket) return
        const lists = result.filter(i => i.kind === 'playlist' || i.kind === 'crate')
        if (fresh) {
          const old = new Map(items.map(i => [i.id, i]))
          added = new Set(lists.filter(i => added.has(i.id) || old.get(i.id)?.name !== i.name || old.get(i.id)?.count !== i.count).map(i => i.id))
        }
        items = lists
      }
    } catch (e) {
      if (current !== ticket) return
      if (e instanceof EngineError && e.code === 'denied') {
        items = []
        note = p.name + ' keeps their lists private.'
      } else note = 'Could not refresh lists. ' + (e as Error).message
    }
    loading = false
    onopened?.()
  }
  async function request(i: Item) {
    if (!open) return
    busy = i.id
    try { await call('remote', 'share_request', { kind: i.kind, id: i.id, from_profile: open.id }); items = items.map(x => x.id === i.id ? { ...x, requested: 'pending' } : x); say(`Asked ${open.name} for ${i.name}.`) }
    catch (e) { say((e as Error).message || 'Couldn\'t send the request.') }
    busy = null
  }
  async function play(i: Item) {
    if (!open) return
    busy = i.id
    try { await player.playList({ id: i.id, as_profile: open.id }) }
    catch (e) { say(e instanceof EngineError && ['bad_params', 'denied', 'not_implemented'].includes(e.code) ? 'Playing someone else\'s list arrives with the next server update.' : (e as Error).message) }
    busy = null
  }
  async function sendDj(i: Item) {
    if (!open || busy) return
    busy = i.id
    try { await dj.openAi(i.id, i.kind === 'crate' ? 'crate' : 'playlist', dj.prefs.style, { owner: open.id, name: i.name }) }
    catch (e) { say((e as Error).message) }
    finally { busy = null }
  }
  async function copy(i: Item) {
    if (!open) return
    busy = i.id
    try { await call('playlists', 'copy', { id: i.id, from_profile: open.id }); say(`Copied ${i.name} to your playlists.`) }
    catch (e) { say(e instanceof EngineError && ['not_implemented', 'not_found', 'bad_params'].includes(e.code) ? 'Copying arrives with the next server update.' : (e as Error).message) }
    busy = null
  }
  import { listMenu } from '../lib/listMenu'
  function sharedActions(i: Item) {
    const kind = i.kind === 'crate' ? 'crate' : 'playlist'
    const mix = canDj && i.can_copy === true && i.count !== 0
    return listMenu(kind, {
      play: () => play(i),
      dj: mix ? () => open && dj.openManual({ id: i.id, name: i.name, owner: open.id, smart: false, kind }) : undefined,
      ai: mix ? () => sendDj(i) : undefined,
      copy: () => copy(i),
    }, { busy: !!busy })
  }
</script>

{#if $roster.error && !$roster.missing}<button class="amp-btn small" onclick={() => refreshProfiles(true)}>Retry profiles</button>{/if}
{#if own}
  <div class="row" role="group" aria-label="Playlist location">
    <Chip selected={location === 'all'} onclick={() => choose('all')}>All devices</Chip>
    <Chip selected={location === 'local'} onclick={() => choose('local')}>This device</Chip>
    <Chip selected={location === 'server'} onclick={() => choose('server')}>{serverName}</Chip>
    {#each own.devices ?? [] as d (d.id)}
      <Chip selected={location === d.id} onclick={() => choose(d.id)}>{d.name}</Chip>
    {/each}
  </div>
{/if}
{#if (location === 'all' && (people.length || own)) || backups}
  <section class="people" aria-label={backups ? 'Playlist backups' : 'People'}>
    {#if !backups}
    <h2 id="people-h">People</h2>
    <div class="row">
      {#if own}
        {@const profile = own}
        <button class="who" class:on={open?.id === profile.id} aria-expanded={open?.id === profile.id} onclick={() => show(profile)}>My backups</button>
      {/if}
      {#each people as p (p.id)}
        <button class="who" class:on={open?.id === p.id} aria-expanded={open?.id === p.id} onclick={() => show(p)}>
          <span class="ava" style:background={p.color}>{letter(p)}</span><span class="nm">{p.name}</span>
        </button>
      {/each}
    </div>
    {/if}
    {#if open}
      <div class="theirs" aria-live="polite">
        <div class="head">{open.name}'s lists{open.why === 'parent' ? " · you're a parent" : ''}</div>
        {#if loading && !items.length}<p class="dim">Loading…</p>
        {:else if note}<p class="dim">{note}</p>
        {:else if !visible.length}<p class="dim">{backups ? 'No matching backed-up playlists.' : 'Nothing shared yet.'}</p>{/if}
        <ul>
          {#each visible as i (i.kind + i.id)}
            <li>
              {#if added.has(i.id)}<b>New</b>{/if}{#if unlisted(i)}
                <span class="mark u" aria-label="Unlisted">U</span><span class="nm">{i.name}</span>
                {#if requested(i)}<span class="dim">Requested</span>
                {:else}<button class="amp-btn small warn" disabled={busy === i.id} onclick={() => request(i)}>Request</button>{/if}
              {:else}
                <span class="mark p" aria-hidden="true">{i.kind === 'crate' ? 'C' : 'P'}</span><span class="nm">{i.name}{#if i.count != null}<span class="dim"> · {i.count}</span>{/if}</span>
                {#if open?.id === own?.id}<Share kind="list" id={i.id} title={i.name} />{/if}
                {#each sharedActions(i) as item (item.key)}
                  <button class="amp-btn small" disabled={item.disabled} onclick={() => item.onselect()}>{item.label}</button>
                {/each}
              {/if}
            </li>
          {/each}
        </ul>
      </div>
    {/if}
    {#if msg}<p class="dim" role="status">{msg}</p>{/if}
  </section>
{/if}

<style>
  .people { display: flex; flex-direction: column; gap: 8px; }
  h2 { margin: 0; font-size: 13px; letter-spacing: .4px; text-transform: uppercase; color: var(--amp-text-dim); }
  .row[role="group"] { flex-wrap: wrap; }
  .row { display: flex; gap: 10px; overflow-x: auto; padding-bottom: 2px; }
  .who { display: flex; flex-direction: column; align-items: center; gap: 4px; min-width: 56px; padding: 4px; border: 0; border-radius: var(--amp-radius); background: transparent; color: inherit; font: inherit; cursor: pointer; }
  .who.on { background: var(--amp-selected); }
  .ava { width: 40px; height: 40px; border-radius: 50%; background: var(--amp-accent); color: var(--amp-on-accent); display: grid; place-items: center; font-weight: 800; }
  .nm { font-size: 12.5px; font-weight: 600; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .theirs { border: 1px solid var(--amp-line); border-radius: var(--amp-radius); padding: 10px; display: flex; flex-direction: column; gap: 6px; }
  .head { font-weight: 700; font-size: 13.5px; }
  ul { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
  li { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  li .nm { flex: 1 1 90px; font-size: 14px; }
  .mark { width: 22px; height: 22px; flex: none; border-radius: 50%; border: 1.5px solid currentColor; display: grid; place-items: center; font-size: 11px; font-weight: 800; }
  .mark.u { color: var(--amp-warn); } .mark.p { color: var(--amp-ok); }
  .dim { color: var(--amp-text-dim); font-size: 12.5px; margin: 0; }
  .warn { border-color: var(--amp-warn); color: var(--amp-warn-soft); }
</style>
