<script lang="ts">
  import BackupFolders from './BackupFolders.svelte'
  // ICQ › Accounts (issue 301, "AMP Verse Remote mockup"). One profile per person: progress, lists and
  // notes follow the person to every device they link. Parental controls and ratings appear only where the
  // server says this caller may manage them (the server's own admin view); the server enforces it either way.
  import { onMount } from 'svelte'
  import ProfilePage from './ProfilePage.svelte'
  import { Dialog, HoldButton } from '@amp/kit'
  import { call } from '../../lib/engine'

  import { roster, refreshProfiles, queueProfile, type ProfileEdit, profilePanel, type Profile, type Visibility, type Rating, type Device } from '../../lib/profiles'
  interface Request { request: string, status?: string, from_profile: string, from_name?: string, kind: string, name: string }

  let { say }: { say?: (text: string) => void } = $props()
  let number = $state('')

  let phase: 'loading' | 'ready' | 'missing' = $state('loading')
  let profiles: Profile[] = $state([])
  let requests: Request[] = $state([])
  let grants: Request[] = $state([])
  let accessError = $state(false)
  let open: string | null = $state(null)
  let busy = $state(false)
  let note = $state('')
  let dialog: 'new' | 'link' | 'password' | 'rename' | 'device' | null = $state(null)
  let renaming: { profile: Profile, device?: Device } | null = $state(null)
  let nameField = $state('')
  let digits = $state('')
  const validNumber = $derived(/^[0-9]{7}$/.test(digits))
  let passwordField = $state('')
  let linkTo: Profile | null = $state(null)

  const VIS: { id: Visibility, name: string, about: string }[] = [
    { id: 'public', name: 'Public', about: 'Everyone at home can browse their lists.' },
    { id: 'unlisted', name: 'Unlisted', about: 'Hidden, but lists they share by link open.' },
    { id: 'private', name: 'Private', about: 'Only them, their parents and the server admin.' },
  ]
  const RATINGS: { id: Rating, name: string, about: string }[] = [
    { id: 'all', name: 'All ages', about: 'clean only' },
    { id: 'teen', name: 'Teen', about: 'PG-13' },
    { id: 'explicit', name: 'Explicit (R)', about: 'strong language' },
    { id: 'adult', name: 'Adult (18+)', about: 'everything' },
  ]
  const ratingName = (r?: Rating) => RATINGS.find(x => x.id === r)?.name ?? 'Adult (18+)'
  const visName = (v: Visibility) => VIS.find(x => x.id === v)?.name ?? v
  const mine = $derived(profiles.find(p => p.this_device || p.me) ?? null)
  const nameOf = (id: string) => profiles.find(p => p.id === id)?.name ?? 'Someone'
  const initial = (p: Profile) => p.avatar?.kind === 'emoji' && p.avatar.emoji ? p.avatar.emoji : (p.name.trim()[0] ?? '?').toUpperCase()

  let loadFailed = $state(false)
  let requestVersion = 0
  async function loadRequests() {
    const version = ++requestVersion
    try {
      const next = await call<Request[]>('icq', 'requests', { status: 'all' })
      if (version !== requestVersion) return
      // Older replies may omit status for pending requests.
      requests = next.filter(r => !r.status || r.status === 'pending')
      grants = next.filter(r => r.status === 'allowed')
      accessError = false
    } catch {
      if (version !== requestVersion) return
      requests = []
      grants = []
      accessError = true
    }
  }
  onMount(() => {
    const stop = roster.subscribe(snapshot => {
      const selected = profiles.find(p => p.id === open)
      const editing = selected && dirty(selected)
      const previous = profiles.find(p => p.me || p.this_device)?.id
      profiles = snapshot.rows ?? []
      const current = profiles.find(p => p.me || p.this_device)
      if (!snapshot.rows || previous !== current?.id) {
        requests = []
        grants = []
        accessError = false
        requestVersion++
        open = null
        dialog = null
        passwordField = ''
        draft = null
      }
      const next = profiles.find(p => p.id === open)
      if (next && !editing) draft = draftOf(next)
      if (!next && profiles.length) toggleOpen(profiles.find(p => p.id === profilePanel.selected) ?? current ?? profiles[0])
      phase = snapshot.missing ? 'missing' : snapshot.rows || snapshot.error ? 'ready' : 'loading'
      if (loadFailed) note = ''
      loadFailed = !!snapshot.error
      if (snapshot.error) note = snapshot.rows ? 'Showing saved profiles. Refresh failed. ' + snapshot.error : 'Couldn’t load profiles. ' + snapshot.error
      if (snapshot.rows && !snapshot.error && !document.hidden && !dialog) void loadRequests()
    })
    return () => { requestVersion++; stop() }
  })
  function answerLink(p: Profile, request: string, allow: boolean) {
    return act(() => call('icq', 'profile_answer_link', { profile: p.id, request, allow }),
      allow ? 'Approved. The new device will link automatically when it reconnects.' : 'Link denied.')
  }

  async function act(fn: () => Promise<unknown>, done?: string) {
    busy = true; note = ''
    try { await fn(); if (done) say?.(done); await refreshProfiles(true); return true }
    catch (e) { note = String(e).replace(/^Error:\s*/, '') || 'That didn\'t work.'; return false }
    finally { busy = false }
  }

  const answer = (r: Request, allow: boolean) =>
    act(() => call('icq', allow ? 'share_grant' : 'share_decline', { request: r.request }), allow ? `${r.from_name ?? nameOf(r.from_profile)} can see ${r.name} now.` : 'Request declined.')

  function startRename(p: Profile, d?: Device) { digits = ''; renaming = { profile: p, device: d }; nameField = d ? d.name : p.name; note = ''; dialog = d ? 'device' : 'rename' }
  async function saveName() {
    const name = nameField.trim(); if (!name || !renaming) return
    const { profile, device } = renaming
    if (!device) {
      if (digits && !validNumber) return
      dialog = null
      renaming = null
      void queueProfile(profile.id, [['profile_rename', { name, ...(profile.uin_generated && digits ? { uin: digits } : {}) }]])
      return
    }
    const ok = await act(() => call('icq', 'device_rename', { device: device.id, name }), `Renamed to ${name}.`)
    if (ok) { dialog = null; renaming = null }
    else if (device && /unknown|not found|not implemented/i.test(note)) note = 'Renaming devices arrives with the next server update.'
  }
  async function create() {
    const name = nameField.trim(); if (!name) return
    if (!validNumber) return
    if (await act(() => call('icq', 'profile_create', { name, uin: digits }), `${name} added.`)) dialog = null
  }
  function startLink(p: Profile) { linkTo = p; passwordField = ''; note = ''; dialog = 'link' }
  async function link() {
    if (!linkTo) return
    const p = linkTo
    const params = passwordField ? { profile: p.id, password: passwordField } : { profile: p.id }
    passwordField = ''
    if (await act(async () => {
      const result = await call<{ pending?: boolean }>('icq', 'profile_link', params)
      say?.(result?.pending ? 'Request sent. Approve on a linked device; this device will reconnect automatically.' : `This device is linked to ${p.name}.`)
    })) dialog = null
  }
  function startPassword(p: Profile) { linkTo = p; passwordField = ''; note = ''; dialog = 'password' }
  async function savePassword(clear = false) {
    if (!linkTo) return
    const p = linkTo
    const password = clear ? null : passwordField
    passwordField = ''
    if (await act(() => call('icq', 'profile_set_password', { profile: p.id, password }), clear ? 'Password removed.' : 'Password saved.')) dialog = null
  }
  // Edits to an open profile are drafted and sent together with Save, which says when they went through.
  interface Draft { visibility: Visibility, child: boolean, parents: string[], max_rating: Rating, allow_unrated: boolean, role: 'admin' | 'user' }
  let draft: Draft | null = $state(null)
  let savedNote = $state('')
  const draftOf = (p0: Profile): Draft => {
    const p = { ...p0, ...(p0.pending ?? {}) }
    return { visibility: p.visibility, child: !!p.child, parents: [...(p.parents ?? [])], max_rating: p.max_rating ?? 'adult', allow_unrated: !!p.allow_unrated, role: p.role ?? 'user' }
  }
  function toggleOpen(p: Profile) { profilePanel.selected = open = p.id; draft = draftOf(p); savedNote = '' }
  // Issue 360: the detail panel always shows someone; this device's profile first.

  const same = (a: string[], b: string[]) => a.length === b.length && a.every(x => b.includes(x))
  function changes(p: Profile, d: Draft) {
    const was = draftOf(p)
    return {
      visibility: d.visibility !== was.visibility,
      parents: d.child !== was.child || !same(d.parents, was.parents),
      limits: d.max_rating !== was.max_rating || d.allow_unrated !== was.allow_unrated,
      role: d.role !== was.role,
    }
  }
  const dirty = (p: Profile) => !!draft && Object.values(changes(p, draft)).some(Boolean)
  async function save(p: Profile) {
    if (!draft) return
    const d = $state.snapshot(draft), c = changes(p, d)
    const edits: ProfileEdit[] = []
    if (c.visibility) edits.push(['profile_set_visibility', { visibility: d.visibility }])
    if (c.parents) edits.push(['profile_set_parents', { parents: d.child ? d.parents : [], child: d.child }])
    if (c.limits) edits.push(['profile_set_limits', { max_rating: d.max_rating, allow_unrated: d.allow_unrated }])
    if (c.role) edits.push(['profile_set_role', { role: d.role }])
    busy = true
    savedNote = 'Changes pending'
    const ok = await queueProfile(p.id, edits)
    busy = false
    if (open === p.id) savedNote = ok ? 'Changes saved' : ''
  }
  const setVisibility = (p: Profile, visibility: Visibility) => act(() => call('icq', 'profile_set_visibility', { profile: p.id, visibility }))
  const setLimits = (p: Profile, max_rating: Rating, allow_unrated: boolean) => act(() => call('icq', 'profile_set_limits', { profile: p.id, max_rating, allow_unrated }))
  const setChild = (p: Profile, child: boolean) => act(() => call('icq', 'profile_set_parents', { profile: p.id, parents: p.parents ?? [], child }))
  const toggleParent = (p: Profile, parent: string) => {
    const now = new Set(p.parents ?? []); if (now.has(parent)) now.delete(parent); else now.add(parent)
    return act(() => call('icq', 'profile_set_parents', { profile: p.id, parents: [...now], child: true }))
  }
  const confirmOwner = (p: Profile) => act(() => call('icq', 'profile_set_role', { profile: p.id, role: 'super_admin' }), `${p.name} is the Super Admin.`)
  const unlink = (p: Profile, d: Device) => act(() => call('icq', 'profile_unlink', { device: d.id }), `${d.name} unlinked from ${p.name}.`)
  const resetPassword = (p: Profile) => act(() => call('icq', 'profile_reset_password', { profile: p.id }), `${p.name}'s password was reset.`)
  const remove = (p: Profile) => act(() => call('icq', 'profile_remove', { profile: p.id }), `${p.name}'s profile was removed.`)
  let viewing = $state('')
  const visitor = $derived(profiles.find(p => p.id === viewing))
</script>

<div class="split">
  <div class="col">
{#if phase === 'ready'}
  {#if accessError}
    <div class="panel" role="status">
      Couldn’t load access requests and approvals.
      <button class="amp-btn small" disabled={busy} onclick={() => void loadRequests()}>Retry</button>
    </div>
  {/if}
  {#if requests.length}
    <section class="panel requests" aria-labelledby="share-req">
      <div class="rhead"><h2 id="share-req">Requests</h2><span class="count" aria-label="{requests.length} waiting">{requests.length}</span></div>
      <ul>
        {#each requests as r (r.request)}
          <li>
            <span class="ava small" style:background={profiles.find(p => p.id === r.from_profile)?.color}>{(r.from_name ?? nameOf(r.from_profile))[0]}</span>
            <span class="txt"><b>{r.from_name ?? nameOf(r.from_profile)}</b> requested <b>{r.name}</b></span>
            <button class="amp-btn small" disabled={busy} onclick={() => answer(r, false)}>Deny</button>
            <button class="amp-btn small primary" disabled={busy} onclick={() => answer(r, true)}>Allow</button>
          </li>
        {/each}
      </ul>
    </section>
  {/if}

  {#if grants.length}
    <details class="panel">
      <summary>Approved access ({grants.length})</summary>
      <ul>
        {#each grants as r (r.request)}
          <li><b>{r.from_name ?? nameOf(r.from_profile)}</b> can access <b>{r.name}</b> ({r.kind})</li>
        {/each}
      </ul>
    </details>
  {/if}

  <section class="panel" aria-labelledby="profiles-h">
    <div class="rhead">
      <h2 id="profiles-h">Accounts</h2><span class="meta">{profiles.length}</span>
      <span class="grow"></span>
      <button class="amp-btn small primary" onclick={() => { digits = ''; nameField = ''; note = ''; dialog = 'new' }}>+ New profile</button>
    </div>
    {#if profiles.some(t => t.link_requests?.length)}<div class="requests" role="region" aria-label="Requests"><div class="reqhead"><b>Requests</b><span class="count">{profiles.reduce((n, t) => n + (t.link_requests?.length ?? 0), 0)}</span></div>
    {#each profiles as target (target.id)}
      {#each target.link_requests ?? [] as request (request.request)}
        <div class="req">
          <span class="ava sm" style:background={target.color}>{initial(target)}</span>
          <p><b>{request.name}</b> wants to link to <b>{target.name}</b>'s profile.</p>
          {#if target.role === 'admin'}<p class="amp-help">Approving gives this device {target.super_admin ? 'Super Admin' : 'Admin'} access.</p>{/if}
          <div class="dev">
            <button class="amp-btn small primary" disabled={busy} onclick={() => answerLink(target, request.request, true)}>Allow</button>
            <button class="amp-btn small" disabled={busy} onclick={() => answerLink(target, request.request, false)}>Deny</button>
          </div>
        </div>
      {/each}
    {/each}
    </div>{/if}
    {#each profiles as target (target.id)}
      {#if target.link_status}
        <p class="amp-help" role="status">{target.name} · {target.link_status === 'approved' ? 'Approved. This device will finish linking automatically.' : 'Waiting for approval on a linked device or from an admin. Requests expire in 10 minutes.'}</p>
      {/if}
    {/each}
    {#if !profiles.length && !loadFailed}
      <p class="meta">No profiles yet. Make one for each person at home, then link their phones and computers to it.</p>
    {/if}
    <input type="search" inputmode="numeric" aria-label="Find account by number" placeholder="Find account by number" bind:value={number} />
    {#each ['Admins', 'Adults', 'Children'] as group}
      {@const members = profiles.filter(p => (!number.trim() || String(p.uin ?? '') === number.trim()) && (p.child ? 'Children' : p.role === 'admin' ? 'Admins' : 'Adults') === group)}
      {#if members.length}
      <b class="meta">{group}</b>
      <ul class="people">
      {#each members as p (p.id)}
        <li class:open={open === p.id}>
          <button class="row" aria-expanded={open === p.id} onclick={() => toggleOpen(p)}>
            <span class="ava" style:background={p.color}>{initial(p)}</span>
            <span class="who">
              <span class="name">{p.name}
                {#if p.this_device || p.me}<span class="tag here">THIS DEVICE</span>{/if}
                {#if p.super_admin}<span class="tag gold">SUPER ADMIN</span>{:else if p.role === 'admin'}<span class="tag">ADMIN</span>{/if}
                {#if p.child}<span class="tag">CHILD</span>{/if}
              </span>
              <span class="meta">{#if p.uin}#{p.uin} · {/if}{p.devices.length} {p.devices.length === 1 ? 'device' : 'devices'}{#if p.child && p.parents?.length} · parents: {p.parents.map(nameOf).join(', ')}{/if}</span>
              <span class="chips">
                <span class="chip vis {p.visibility}">{visName(p.visibility)}</span>
                {#if p.max_rating && p.max_rating !== 'adult'}<span class="chip limit">{ratingName(p.max_rating)} max</span>{/if}
                {#if p.has_password}<span class="chip">Password</span>{/if}
              </span>
            </span>
          </button>
          <button class="amp-btn small view" class:parent={p.why === 'parent' || p.why === 'server_admin'} onclick={() => viewing = p.id}>View profile</button>

        </li>
      {/each}
    </ul>
      {/if}
    {/each}
    {#if note && !dialog}<p class="amp-error" role="alert">{note}</p>{/if}
  </section>
{/if}
  </div>
  <div class="col">
    {#if phase === 'ready'}
    {#each profiles as p (p.id)}{#if open === p.id}<aside tabindex="-1" class="panel pdetail" aria-label="{p.name}">
            <div class="more">
              <div class="dhead" style:--pc={p.color}><span class="bigava" style:border-color={p.color} style:background={p.color}>{initial(p)}</span>
                <div><h3 class="dname">{p.name}{#if p.uin} #{p.uin}{/if}</h3><span class="meta">{p.super_admin ? 'Super Admin' : p.child ? 'Child' : p.role === 'admin' ? 'Admin' : 'User'}{#if p.child && p.parents?.length} · {p.parents.map(nameOf).join(' & ')}{/if} · {p.devices.length} {p.devices.length === 1 ? 'device' : 'devices'}</span></div></div>
              <div class="block">
                {#if p.can_install_owner}
                  <p class="amp-help">Only confirm the original installer. This permanently ties server ownership to {p.name} and grants Super Admin access to their linked devices.</p>
                  <HoldButton label="Hold to confirm {p.name} as Super Admin" done="Confirmed" onconfirm={() => confirmOwner(p)} />
                {/if}
                <h3>Linked devices</h3>
                {#each p.devices as d (d.id)}
                  <div class="dev"><span>{d.name}{#if d.this}<span class="tag current"><span aria-hidden="true">●</span> This device</span>{/if}</span>
                    {#if d.this || p.manage || p.this_device || p.me}<button class="amp-btn small" disabled={busy} aria-label="Rename {d.name}" onclick={() => startRename(p, d)}>Rename</button>{/if}{#if (!p.super_admin || p.devices.length > 1) && (p.can_bypass || p.manage || ((p.this_device || p.me) && !p.child))}<button class="amp-btn small" disabled={busy} onclick={() => unlink(p, d)}>Unlink</button>{/if}</div>
                {:else}<p class="meta">No devices yet.</p>{/each}
                {#if !(p.this_device || p.me || p.link_status)}<button class="amp-btn" disabled={busy} onclick={() => startLink(p)}>Link this device to {p.name}</button>{/if}
                {#if p.this_device || p.me || p.manage}<button class="amp-btn" disabled={busy} onclick={() => startRename(p)}>Change name</button>{/if}
              </div>

              {#if p.this_device || p.me}
                <div class="block">
                  <h3 id="vis-{p.id}">Who can see your lists</h3>
                  <div class="seg" role="radiogroup" aria-labelledby="vis-{p.id}">
                    {#each VIS as v (v.id)}
                      <button role="radio" aria-checked={draft?.visibility === v.id} class:on={draft?.visibility === v.id} disabled={busy} onclick={() => draft && (draft.visibility = v.id)}>{v.name}</button>
                    {/each}
                  </div>
                  <p class="meta">{VIS.find(v => v.id === draft?.visibility)?.about} Songs are always listed. Each playlist, crate and book can have its own setting.</p>
                  <button class="amp-btn" onclick={() => startPassword(p)}>{p.has_password ? 'Change profile password' : 'Set a profile password'}</button>
                  {#if !p.manage}
                    <div class="savebar">
                      <button class="amp-btn primary" disabled={busy || !dirty(p)} onclick={() => save(p)}>{busy ? 'Saving…' : 'Save'}</button>
                      {#if busy && savedNote}<span role="status">{savedNote}</span>{:else if dirty(p)}<span class="meta">Unsaved changes</span>{:else if savedNote}<span class="ok" role="status">{savedNote}</span>{/if}
                    </div>
                  {/if}
                </div>
                <div class="block"><BackupFolders /></div>
              {/if}

              {#if p.manage}
                <div class="block admin">
                  <h3>Parental controls <span class="tag gold">SERVER ONLY</span></h3>
                  {#if p.pending && Object.keys(p.pending).length}
                    <p class="pending" role="status">Saved, not applied yet. The server applies these when {p.name}'s devices next connect.</p>
                  {/if}
                  <label class="line"><span><b>Child profile</b><span class="meta">Can have parents and rating limits</span></span>
                    <input type="checkbox" role="switch" checked={!!draft?.child} disabled={busy} onchange={e => draft && (draft.child = e.currentTarget.checked)} /></label>
                  {#if draft?.child}
                    <div class="meta">Parents can view {p.name}'s listening even when it's private.</div>
                    <div class="chips">
                      {#each profiles.filter(x => x.id !== p.id && !x.child) as x (x.id)}
                        <label class="pick"><input type="checkbox" checked={draft?.parents.includes(x.id)} disabled={busy} onchange={() => draft && (draft.parents = draft.parents.includes(x.id) ? draft.parents.filter(y => y !== x.id) : [...draft.parents, x.id])} /> {x.name}</label>
                      {/each}
                    </div>
                  {/if}
                  <h3 id="rt-{p.id}">Allowed ratings</h3>
                  <div class="ratings" role="radiogroup" aria-labelledby="rt-{p.id}">
                    {#each RATINGS as r (r.id)}
                      <label class:on={draft?.max_rating === r.id}><input type="radio" name="rt-{p.id}" checked={draft?.max_rating === r.id} disabled={busy} onchange={() => draft && (draft.max_rating = r.id)} /><b>{r.name}</b><span class="meta">{r.about}</span></label>
                    {/each}
                  </div>
                  <label class="line"><span><b>Allow unrated</b><span class="meta">Songs nobody has rated yet</span></span>
                    <input type="checkbox" role="switch" checked={!!draft?.allow_unrated} disabled={busy} onchange={e => draft && (draft.allow_unrated = e.currentTarget.checked)} /></label>
                  {#if p.can_promote !== false}
                  <label class="line"><span><b>Admin</b><span class="meta">Can manage this server</span></span>
                    <input type="checkbox" role="switch" checked={draft?.role === 'admin'} disabled={busy} onchange={e => draft && (draft.role = e.currentTarget.checked ? 'admin' : 'user')} /></label>
                  {/if}
                  <div class="btns">
                    {#if !(p.this_device || p.me || p.link_status)}<button class="amp-btn" disabled={busy} onclick={() => startLink(p)}>Link without password</button>{/if}
                    {#if p.has_password}<button class="amp-btn warn" disabled={busy} onclick={() => resetPassword(p)}>Reset password</button>{/if}
                  </div>
                  <p class="meta">Admin actions are noted in Remote's activity. Passwords are never shown.</p>
                  <div class="savebar">
                    <button class="amp-btn primary" disabled={busy || !dirty(p)} onclick={() => save(p)}>{busy ? 'Saving…' : 'Save'}</button>
                    <HoldButton label="Hold to remove {p.name}'s profile" done="Removed" onconfirm={() => remove(p)} />
                    {#if busy && savedNote}<span role="status">{savedNote}</span>{:else if dirty(p)}<span class="meta">Unsaved changes</span>{:else if savedNote}<span class="ok" role="status">{savedNote}</span>{/if}
                  </div>
                </div>
              {/if}
            </div>
    </aside>{/if}{/each}
    {/if}
  </div>
</div>

{#if visitor}
  <Dialog open={true} title={visitor.name + (visitor.uin ? ' · #' + visitor.uin : '')} onclose={() => viewing = ''}>
    {#key visitor.id}<ProfilePage owner={visitor.id} mine={!!(visitor.me || visitor.this_device)} />{/key}
  </Dialog>
{/if}
{#snippet accountNumber()}
  <label for="account-number">ICQ account number</label>
  <input id="account-number" class="amp-field" type="text" inputmode="numeric" pattern="[0-9]{7}" maxlength="7" placeholder="1234567" bind:value={digits} />
  <p class="amp-help">Choose seven digits. Others on this server can see this number. Once chosen, it stays with your account.</p>
{/snippet}
<Dialog open={dialog === 'new'} title="New profile" onclose={() => (dialog = null)}>
  <label class="amp-help" for="np-name">Name</label>
  <input id="np-name" class="amp-field" bind:value={nameField} maxlength="40" onkeydown={e => e.key === 'Enter' && create()} />
  {@render accountNumber()}
  <p class="amp-help">Progress, playlists and notes belong to the person, on every device they link.</p>
  {#if note && dialog}<p class="amp-error">{note}</p>{/if}
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (dialog = null)}>Cancel</button>
    <button class="amp-btn primary" disabled={busy || !nameField.trim() || !validNumber} onclick={create}>Create</button>
  {/snippet}
</Dialog>

<Dialog open={dialog === 'link'} title="Link this device to {linkTo?.name ?? ''}" onclose={() => (dialog = null)}>
  {#if linkTo?.has_password && !linkTo?.manage && !linkTo?.can_bypass}
    <label class="amp-help" for="lk-pw">{linkTo.name}'s profile password</label>
    <input id="lk-pw" class="amp-field" type="password" autocomplete="current-password" bind:value={passwordField} onkeydown={e => e.key === 'Enter' && link()} />
    <p class="amp-help">Forgot it? The server admin can link this device or reset the password.</p>
  {:else}
    <p>This device's progress, lists and notes will be {linkTo?.name}'s.</p>
  {/if}
  {#if !linkTo?.can_bypass && !linkTo?.manage && linkTo?.needs_approval !== false}
    <p class="amp-help">Approve on a device already linked to this profile or ask a server admin. This device will link automatically when it reconnects within 10 minutes.</p>
  {/if}
  {#if note && dialog}<p class="amp-error">{note}</p>{/if}
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (dialog = null)}>Cancel</button>
    <button class="amp-btn primary" disabled={busy || (!!linkTo?.has_password && !linkTo?.manage && !linkTo?.can_bypass && !passwordField)} onclick={link}>{linkTo?.can_bypass || linkTo?.manage || linkTo?.needs_approval === false ? 'Link' : 'Request link'}</button>
  {/snippet}
</Dialog>

<Dialog open={dialog === 'rename' || dialog === 'device'} title={dialog === 'device' ? 'Rename device' : 'Change profile name'} onclose={() => (dialog = null)}>
  <label class="amp-help" for="rn-name">{dialog === 'device' ? 'Device name' : 'Name'}</label>
  <input id="rn-name" class="amp-field" bind:value={nameField} maxlength="32" onkeydown={e => e.key === 'Enter' && saveName()} />
  {#if dialog === 'rename' && renaming?.profile.uin_generated}{@render accountNumber()}{/if}
  {#if dialog === 'device'}<p class="amp-help">Shown in Remote, Library and Cast, for example "Pedro's phone".</p>{/if}
  {#if note && dialog}<p class="amp-error">{note}</p>{/if}
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (dialog = null)}>Cancel</button>
    <button class="amp-btn primary" disabled={busy || !nameField.trim() || (!!digits && !validNumber)} onclick={saveName}>Save</button>
  {/snippet}
</Dialog>

<Dialog open={dialog === 'password'} title="Profile password" onclose={() => (dialog = null)}>
  <p class="amp-help">Needed to link a new device to {linkTo?.name}. The server admin can always link or reset it.</p>
  <label class="amp-help" for="pw-new">New password</label>
  <input id="pw-new" class="amp-field" type="password" autocomplete="new-password" bind:value={passwordField} />
  {#if note && dialog}<p class="amp-error">{note}</p>{/if}
  {#snippet actions()}
    {#if linkTo?.has_password}<button class="amp-btn" disabled={busy} onclick={() => savePassword(true)}>Remove password</button>{/if}
    <button class="amp-btn primary" disabled={busy || passwordField.length < 6} onclick={() => savePassword()}>Save</button>
  {/snippet}
</Dialog>

<style>
  .pdetail .ratings { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 0; border: 1px solid var(--amp-border); border-radius: var(--amp-radius-pill); overflow: hidden; }
  .pdetail .ratings label { position: relative; flex-direction: row; justify-content: center; padding: 9px 6px; border: 0; border-radius: 0; background: none; text-align: center; cursor: pointer; }
  .pdetail .ratings label + label { border-left: 1px solid var(--amp-border); }
  .pdetail .ratings label .meta { display: none; }
  .pdetail .ratings input { position: absolute; inset: 0; width: 100%; height: 100%; margin: 0; opacity: 0; cursor: pointer; }
  .pdetail .ratings label b { font-size: 13px; white-space: nowrap; }
  .pdetail .ratings label.on { background: color-mix(in srgb, var(--amp-warn) 16%, var(--amp-bg)); color: var(--amp-warn); }
  .pdetail .ratings label:has(input:disabled) { cursor: default; opacity: .6; }
  .split { display: grid; grid-template-columns: repeat(2,minmax(0,1fr)); gap: 16px; align-items: start; }
  .col { display: flex; flex-direction: column; gap: 16px; min-width: 0; }
  .expand { background: transparent; color: inherit; font: inherit; border: 0; cursor: pointer; padding: 8px 0; }
  @media (max-width: 1000px) { .split { grid-template-columns: minmax(0,1fr); } }
  .pdetail .more { padding: 0; }
  .dhead { display: flex; align-items: center; gap: 16px; padding: 16px; border-radius: var(--amp-radius-lg); background: linear-gradient(120deg, color-mix(in srgb, var(--pc) 40%, var(--amp-panel)), var(--amp-panel)); }
  .bigava { width: 76px; height: 76px; flex: none; border-radius: 50%; display: grid; place-items: center; font: 800 30px var(--amp-font); color: var(--amp-text); border: 3px solid; box-shadow: 0 0 0 3px var(--amp-panel); }
  .dname { margin: 0; font: 800 28px/1.1 var(--amp-font); }
  .people > li.open { background: color-mix(in srgb, var(--amp-accent) 9%, transparent); box-shadow: inset 3px 0 0 var(--amp-accent); }
  .requests { display: flex; flex-direction: column; gap: 8px; padding: 12px 14px; border-radius: var(--amp-radius-md); border: 1px solid var(--amp-accent); background: color-mix(in srgb, var(--amp-accent) 7%, var(--amp-bg)); }
  .reqhead { display: flex; align-items: center; gap: 8px; }
  .reqhead .count { padding: 1px 8px; border-radius: var(--amp-radius-pill); background: var(--amp-accent); color: var(--amp-on-accent); font: 800 12px var(--amp-font); }
  .req { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .req p { flex: 1 1 200px; margin: 0; }
  .ava.sm { width: 30px; height: 30px; font-size: 13px; }
  .panel { background: var(--amp-panel); border: 1px solid var(--amp-line); border-radius: var(--amp-radius-md); padding: 14px; display: flex; flex-direction: column; gap: 10px; }
  .requests { border-color: var(--amp-warn); }
  .rhead { display: flex; align-items: baseline; gap: 8px; }
  .rhead h2 { margin: 0; font-size: 17px; }
  .grow { flex: 1; }
  .meta { color: var(--amp-text-dim); font-size: 12.5px; display: block; }
  .count { margin-left: auto; min-width: 22px; height: 22px; padding: 0 6px; border-radius: 999px; background: var(--amp-warn); color: var(--amp-on-accent); font-size: 12px; font-weight: 800; display: grid; place-items: center; }
  ul { list-style: none; margin: 0; padding: 0; }
  .requests li { display: flex; align-items: center; gap: 8px; padding: 8px 0; border-top: 1px solid var(--amp-line); }
  .requests .txt { flex: 1; font-size: 14px; }
  .people > li { position: relative; border-top: 1px solid var(--amp-line); }
  .people > li:first-child { border-top: 0; }
  .row { width: 100%; display: flex; gap: 12px; padding: 12px 0; border: 0; background: transparent; color: inherit; text-align: left; font: inherit; cursor: pointer; }
  .ava { width: 40px; height: 40px; flex: none; border-radius: 50%; background: var(--amp-accent); color: var(--amp-on-accent); display: grid; place-items: center; font-weight: 800; }
  .ava.small { width: 30px; height: 30px; font-size: 13px; }
  .who { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 4px; padding-right: 90px; }
  .name { font-weight: 700; display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
  .tag { font-size: 10.5px; font-weight: 800; color: var(--amp-text-dim); letter-spacing: .3px; }
  .tag.current { margin-inline-start: 6px; color: var(--amp-ok); }
  .tag.here { color: var(--amp-accent); }
  .tag.gold { color: var(--amp-gold); border: 1px solid var(--amp-gold); border-radius: 999px; padding: 1px 7px; }
  .chips { display: flex; flex-wrap: wrap; gap: 6px; }
  .chip { font-size: 11.5px; font-weight: 600; padding: 3px 8px; border-radius: 6px; background: var(--amp-raised); color: var(--amp-text-soft); }
  .chip.vis.public { color: var(--amp-ok); } .chip.vis.unlisted { color: var(--amp-warn); } .chip.vis.private { color: var(--amp-accent-violet); }
  .chip.limit { color: var(--amp-warn-soft); }
  .view { position: absolute; right: 0; top: 16px; }
  .view.parent { border-color: var(--amp-gold); color: var(--amp-gold); }
  .more { display: flex; flex-direction: column; gap: 12px; padding: 0 0 14px 52px; }
  .block { display: flex; flex-direction: column; gap: 8px; }
  .block.admin { padding: 12px; border-radius: var(--amp-radius); background: var(--amp-field); border: 1px solid var(--amp-border); }
  h3 { margin: 4px 0 0; font-size: 14px; display: flex; align-items: center; gap: 8px; }
  .dev > span:first-child { flex: 1; min-width: 0; overflow-wrap: anywhere; }
  .dev { display: flex; align-items: center; justify-content: space-between; gap: 8px; font-size: 14px; }
  .seg { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 4px; padding: 4px; border-radius: var(--amp-radius); background: var(--amp-field); border: 1px solid var(--amp-border); }
  .seg button { min-height: 40px; border: 0; border-radius: 8px; background: transparent; color: var(--amp-text-muted); font: inherit; font-weight: 600; cursor: pointer; }
  .seg button.on { background: var(--amp-raised); color: var(--amp-text); }
  .line { display: flex; align-items: center; gap: 12px; justify-content: space-between; min-height: 44px; }
  .line input { width: 20px; height: 20px; accent-color: var(--amp-accent); }
  .ratings { display: flex; flex-direction: column; gap: 6px; }
  .ratings label { display: flex; align-items: center; gap: 10px; min-height: 44px; padding: 0 12px; border-radius: var(--amp-radius); border: 1px solid var(--amp-border); }
  .ratings label.on { border-color: var(--amp-accent); }
  .ratings .meta { margin-left: auto; }
  .pick { display: flex; align-items: center; gap: 6px; min-height: 36px; padding: 0 10px; border-radius: 999px; background: var(--amp-raised); font-size: 13px; }
  .btns { display: flex; flex-wrap: wrap; gap: 8px; }
  .warn { border-color: var(--amp-warn); color: var(--amp-warn-soft); }
  @media (max-width: 560px) { .more { padding-left: 0; } }
  .savebar { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; padding-top: 4px; }
  .ok { color: var(--amp-ok); font-weight: 700; font-size: 13px; }
  .pending { margin: 0; padding: 8px 10px; border-radius: var(--amp-radius); background: var(--amp-raised); color: var(--amp-warn-soft); font-size: 13px; }
</style>
