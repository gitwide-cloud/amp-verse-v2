<script lang="ts">
  import { Dialog, HoldButton } from '@amp/kit'
  import ProfilePlaylistEditor from './library/ProfilePlaylistEditor.svelte'
  import PlaylistRow from './library/PlaylistRow.svelte'
  import { player } from '../lib/player.svelte'
  // Playlists › People (issue 301, "AMP Verse Library mockup"): the other profiles at home and their playlists and
  // crates. Public ones can be played or copied. Unlisted ones show only their name with a Request button.
  // Private ones don't appear. Hidden on servers without profiles.
  import { onMount } from 'svelte'
  import { dj } from '../lib/dj.svelte'
  import type { Snippet } from 'svelte'
  import { call, EngineError } from '../lib/engine'

  import type { Profile } from '../lib/profiles'
  interface Item { mirrored?: boolean, smart?: boolean, device?: string, id: string, name: string, kind: string, count?: number, can_copy?: boolean, requested?: string | boolean | null, visibility?: string }

  let { children, stations=false, crates, localIds, canDj = false, oncopy, query = '' }: { children: Snippet<[Set<string>]>, stations?:boolean, crates: boolean, localIds: string[], canDj?: boolean, oncopy?: () => void, query?: string } = $props()
  let location = $state('all')
  let own: Profile | undefined = $state()
  let serverName = $state('Server backups')
  let open = $state<Profile | null>(null)
  let items: Item[] = $state([])
  let ticket = 0
  const other = $derived(!!open && open.id !== own?.id)
  const local = $derived(!other)
  const localKeys = $derived(new Set(localIds))
  const thisDevice = $derived(own?.devices?.find(d => d.this)?.id)
  let editing = $state<{ profile: string, id: string } | null>(null)
  const canEdit = (i: Item) => !other && !!own && i.kind === 'playlist' && !i.smart && !!i.device && i.device !== 'host'
  const replaced = $derived(new Set(local && thisDevice
    ? items.filter(i => i.mirrored && i.device === thisDevice && i.id.startsWith(thisDevice + ':'))
      .map(i => i.id.slice(thisDevice.length + 1)).filter(id => localKeys.has(id))
    : []))
  const visible = $derived(items.filter(i =>
    (!stations || i.smart) && (i.kind === 'crate') === crates && (!other || location === 'all' || i.device === location) &&
    i.name.toLowerCase().includes(query.trim().toLowerCase()) &&
    !(local && !i.mirrored && (localKeys.has(i.id) || (thisDevice && i.id.startsWith(thisDevice + ':') && localKeys.has(i.id.slice(thisDevice.length + 1)))))))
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
        editing = null
        open = null
        items = []
        serverName = 'Server backups'
        location = 'all'; loading = false; note = ''
        if (own) void show(own)
        if (own) void call<{ name?: string, paired?: boolean }>('server', 'remote_status')
          .then(s => { if (s?.paired && s.name) serverName = s.name }).catch(() => {})
      } else if (open && !loading && !snapshot.error) void show(open, true)
    })
    return () => { ticket++; stop() }
  })

  const letter = (p: Profile) => p.avatar?.kind === 'emoji' && p.avatar.emoji ? p.avatar.emoji : (p.name.trim()[0] ?? '?').toUpperCase()
  const unlisted = (i: Item) => i.can_copy === undefined && i.requested !== undefined
  const requested = (i: Item) => i.requested === true || i.requested === 'pending'

  async function show(p: Profile, refresh = false, wait = false) {
    const current = ++ticket
    if (!refresh) location = 'all'
    if (!refresh) { items = []; added = new Set() }
    open = p; note = ''; loading = true
    try {
      for (const fresh of refresh ? [true] : [false, true]) {
        const result = await call<Item[]>('icq', 'share_items', { from_profile: p.id, refresh: fresh, wait })
        if (current !== ticket) return
        const lists = result.filter(i => i.kind === 'playlist' || i.kind === 'crate')
        if (JSON.stringify(items) === JSON.stringify(lists)) continue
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

  }
  async function request(i: Item) {
    if (!open) return
    busy = i.id
    try { await call('icq', 'share_request', { kind: i.kind, id: i.id, from_profile: open.id }); items = items.map(x => x.id === i.id ? { ...x, requested: 'pending' } : x); say(`Asked ${open.name} for ${i.name}.`) }
    catch (e) { say((e as Error).message || 'Couldn\'t send the request.') }
    busy = null
  }
  async function play(i: Item) {
    if (!open) return
    busy = i.id
    try { await player.playList({ id: i.id, as_profile: open.id }, sourceKind(i), i.name) }
    catch (e) { say(e instanceof EngineError && ['bad_params', 'denied', 'not_implemented'].includes(e.code) ? 'Playing someone else\'s list arrives with the next server update.' : (e as Error).message) }
    busy = null
  }
  async function sendDj(i: Item) {
    if (!open || busy) return
    busy = i.id
    try { await dj.openAi(i.id, sourceKind(i), dj.prefs.style, { owner: open.id, name: i.name }) }
    catch (e) { say((e as Error).message) }
    finally { busy = null }
  }
  async function copy(i: Item) {
    if (!open) return
    busy = i.id
    try { await call('playlists', 'copy', { id: i.id, from_profile: open.id }); oncopy?.(); say(`Copied ${i.name} to your playlists.`) }
    catch (e) { say(e instanceof EngineError && ['not_implemented', 'not_found', 'bad_params'].includes(e.code) ? 'Copying arrives with the next server update.' : (e as Error).message) }
    busy = null
  }
  import { listMenu } from '../lib/listMenu'
  let deleting = $state<{ id:string, name:string, profile:string } | null>(null)
  async function deleteStation() {
    const target = deleting
    if (!target || busy || target.profile !== own?.id || other) return
    busy = target.id
    try {
      const result = await call<{deleted:boolean}>('icq', 'share_delete_station', {from_profile:target.profile, id:target.id})
      if (!result.deleted) throw new Error('Server did not confirm deletion.')
      if (own?.id === target.profile && !other) {
        items = items.filter(i => i.id !== target.id)
        void show(own, true, true)
      }
    } catch (e) {
      say(e instanceof EngineError && ['not_implemented','not_found'].includes(e.code)
        ? 'Update the server to delete linked stations.' : (e as Error).message)
    } finally { busy = null; deleting = null }
  }
  function sourceKind(i: Item) {
    return i.kind === 'crate' ? 'crate' : i.smart ? 'smart' : 'playlist'
  }
  function sharedActions(i: Item) {
    const kind = sourceKind(i)
    const mix = canDj && i.can_copy === true && (kind === 'smart' || i.count !== 0)
    return listMenu(kind, {
      play: () => play(i),
      dj: mix ? () => open && dj.openManual({ id: i.id, name: i.name, owner: open.id, smart: kind === 'smart', kind }) : undefined,
      ai: mix ? () => sendDj(i) : undefined,
      copy: () => copy(i),
      remove: i.smart && !other && own && open?.id === own.id
        ? () => { if (own && !other) deleting = {id:i.id, name:i.name, profile:own.id} }
        : undefined,
    }, { busy: !!busy }, i.can_copy && open && !unlisted(i)
      ? { target: { playlist_id: i.id, source_type: kind, as_profile: open.id }, say } : undefined)
  }
</script>

{#if deleting}
  <Dialog open title="Delete station" onclose={() => { if (!busy) deleting = null }}>
    <p>Delete “{deleting.name}” from your profile? Your music files will stay in the library.</p>
    {#snippet actions()}
      <button class="amp-btn" disabled={!!busy} onclick={() => deleting = null}>Cancel</button>
      <HoldButton label="Hold to delete" done="Deleting…" onconfirm={deleteStation} />
    {/snippet}
  </Dialog>
{/if}
{#if editing && editing.profile === own?.id && !other}
  <ProfilePlaylistEditor id={editing.id} profile={editing.profile}
    close={() => { editing = null }} saved={() => { if (own && !other) void show(own, true, true) }}/>
{/if}

{#if $roster.error && !$roster.missing}<button class="amp-btn small" onclick={() => refreshProfiles(true)}>Retry profiles</button>{/if}
<div class="filters">
  {#if other}
  <select class="amp-field" aria-label="Device" bind:value={location}>
    <option value="all">All devices</option>
    {#each open?.devices?.filter(d => !d.this) ?? [] as d (d.id)}<option value={d.id}>{d.name}</option>{/each}
  </select>
  {/if}
  {#if own && people.length}
    <div class="switch">
      <button aria-pressed={!other} onclick={() => own && other && show(own)}>My profile</button>
      <button aria-pressed={other} onclick={() => !other && show(people[0])}>Other profiles</button>
    </div>
  {/if}
</div>
{#if other}
  <div class="profiles">
    {#each people as p (p.id)}
      <button aria-pressed={open?.id === p.id} onclick={() => show(p)}>
        <span style:background={p.color}>{letter(p)}</span>{p.name}
      </button>
    {/each}
  </div>
{/if}
<strong>{other ? open?.name + '’s' : 'My'} {stations?'stations':crates?'crates':'playlists'} · {(local ? localIds.length - replaced.size : 0) + visible.length}</strong>
{#if local}{@render children(replaced)}{/if}
{#if open}
  {@const profile = open}
  {#each visible as i (i.kind + i.id)}
    <PlaylistRow id={i.id} name={i.name} owner={profile.id} mine={!other} fresh={added.has(i.id)}
      source={!other ? (i.smart ? 'Station' : '') : profile.name + ' · ' + (unlisted(i) ? 'Unlisted' : profile.devices?.find(d => d.id === i.device)?.name ?? serverName)}
      badge={i.smart?'◉':crates?'C':'P'} locked={unlisted(i)} pending={requested(i)} request={() => request(i)}
      play={() => play(i)} editable={canEdit(i)} edit={() => { if (canEdit(i)) editing = { profile: profile.id, id: i.id }; else void copy(i) }} disabled={!!busy} empty={!i.smart && i.count === 0}
      more={sharedActions(i).filter(a => a.key !== 'copy' && a.key !== 'play')}/>
  {/each}
  {#if note}<p role="status">{note}</p>
  {:else if loading && !items.length}<p role="status">Loading shared lists…</p>
  {/if}
{/if}
{#if !loading && !note && !visible.length && (!local || !localIds.length)}<p>No matching lists.</p>{/if}
{#if msg}<p role="status">{msg}</p>{/if}
<style>
  .filters,.switch,.profiles{display:flex;align-items:center;gap:5px;flex-wrap:wrap}
  .filters{justify-content:space-between;margin:12px 0}
  select.amp-field{width:auto;max-width:40%;font-size:13px}
  .switch{border:1px solid var(--amp-line);border-radius:24px;padding:2px}
  button{border:0;color:var(--amp-text);background:none;padding:8px;min-height:36px;border-radius:20px;font-weight:600;cursor:pointer}
  .switch [aria-pressed=true]{background:var(--amp-accent);color:var(--amp-bg)}
  .profiles{overflow-x:auto;flex-wrap:nowrap;margin-bottom:12px}
  .profiles button{min-width:74px;overflow-wrap:anywhere}
  .profiles span{display:grid;place-items:center;margin:0 auto 6px;border-radius:50%;width:46px;height:46px;color:var(--amp-bg);background:var(--amp-accent);font-size:20px}
  .profiles [aria-pressed=true] span{outline:2px solid var(--amp-accent);outline-offset:3px}
  strong{display:block;border-bottom:1px solid var(--amp-line);padding:10px 0}
</style>
