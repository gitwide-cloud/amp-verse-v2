<script lang="ts">
  // Settings → Partner servers (spec #57): your other AMP Verse servers (home, office…).
  // Each runs on its own; partners stream and copy each other's Public music and fill gaps in Genius
  // and DJ data. Up to 4 partners. Also the inbox of partners asking for Unlisted songs.
  import { onMount } from 'svelte'
  import { Dialog } from '@amp/kit'
  import PartnerCard from './PartnerCard.svelte'
  import { call, listen, EngineError } from '../../lib/engine'
  import { MAX_PARTNERS, inviteText, readInvite, type AccessRequest, type CopyProgress, type Partner, type PartnerInvite } from '../../lib/partners'

  let partners: Partner[] = $state([])
  let phase: 'loading' | 'ready' | 'missing' | 'error' = $state('loading')
  let lists: Record<string, { id: string, name: string }[]> = $state({})
  let progress: Record<string, CopyProgress> = $state({})
  let requests: AccessRequest[] = $state([])
  let note = $state('')
  let adding: 'choose' | 'invite' | 'join' | null = $state(null)
  let invite: PartnerInvite | null = $state(null)
  let pasted = $state('')
  let joinName = $state('')
  let joining = $state(false)
  let copied = $state(false)

  async function load() {
    try {
      partners = await call<Partner[]>('server', 'partners')
      phase = 'ready'
      for (const p of partners) if (p.online && !lists[p.id]) call<{ id: string, name: string }[]>('server', 'partner_playlists', { id: p.id }).then(l => (lists[p.id] = l)).catch(() => {})
      requests = await call<AccessRequest[]>('server', 'access_requests').catch(() => [])
    } catch (e) { phase = e instanceof EngineError && e.missing ? 'missing' : 'error' }
  }
  onMount(() => {
    load()
    return listen(['server.copy', 'server.access', 'server.partners'], a => {
      if (a.topic === 'server.copy') { const c = a.data as CopyProgress; progress[c.partner] = c; if (c.state === 'finished') load() }
      else load()
    })
  })
  let noteTimer: ReturnType<typeof setTimeout> | undefined
  function say(t: string) { note = t; clearTimeout(noteTimer); noteTimer = setTimeout(() => (note = ''), 8000) }

  async function makeInvite() {
    adding = 'invite'; invite = null
    try { invite = await call<PartnerInvite>('server', 'partner_invite') } catch (e) { adding = null; say((e as Error).message || 'Couldn\'t make an invite.') }
  }
  async function copyInvite() {
    if (!invite) return
    try { await navigator.clipboard.writeText(inviteText(invite)); copied = true; setTimeout(() => (copied = false), 1500) } catch { say('Couldn\'t copy. Select the text and copy it yourself.') }
  }
  const parsed = $derived(readInvite(pasted))
  async function join() {
    if (!parsed) return
    joining = true
    try {
      await call('server', 'partner_connect', { ...parsed, name: joinName.trim() || 'Partner' })
      adding = null; pasted = ''; joinName = ''
      say('Paired. Pick what to copy in its Settings, or just stream when you play.')
      load()
    } catch (e) { say((e as Error).message || 'Couldn\'t pair. Check the invite and that both servers can reach each other.') }
    joining = false
  }
  async function answer(r: AccessRequest, allow: 'once' | 'always' | 'no') {
    try { await call('server', 'access_answer', { request: r.request, allow }); load() } catch { say('Couldn\'t answer that request.') }
  }
  const pending = $derived(requests.filter(r => !r.answer))
  const full = $derived(partners.length >= MAX_PARTNERS)
</script>

<section aria-labelledby="s-partners" class="panel">
  <h2 id="s-partners">Partner servers</h2>
  <p class="amp-help">Pair this server with your others, like Home and Office. Each keeps its own library and playlists. Partners can play and copy each other's Public music and share Genius and DJ data. Up to {MAX_PARTNERS}.</p>
  {#if note}<p class="note" role="status">{note}</p>{/if}

  {#if phase === 'loading'}<p class="amp-help">Loading…</p>
  {:else if phase === 'missing'}<p class="amp-help">Partner servers come with the next server update.</p>
  {:else if phase === 'error'}<p class="amp-help">Couldn't load partners. <button class="link" onclick={load}>Try again</button></p>
  {:else}
    {#if pending.length}
      <div class="inbox" aria-labelledby="s-ask">
        <h3 id="s-ask">Asking for access</h3>
        <ul>
          {#each pending as r (r.request)}
            <li>
              <div><b>{r.partner_name ?? 'A partner'}</b> wants {r.songs.length === 1 ? `“${r.songs[0].title}” – ${r.songs[0].artist}` : `${r.songs.length} Unlisted songs`}
                {#if r.songs.length > 1}<details><summary>Show songs</summary><ul class="songs">{#each r.songs.slice(0, 50) as s}<li>{s.title} – {s.artist}</li>{/each}</ul></details>{/if}</div>
              <button class="amp-btn small primary" onclick={() => answer(r, 'once')}>Allow once</button>
              <button class="amp-btn small" onclick={() => answer(r, 'always')}>Always allow</button>
              <button class="amp-btn small ghost" onclick={() => answer(r, 'no')}>No</button>
            </li>
          {/each}
        </ul>
      </div>
    {/if}

    {#if partners.length}
      <ul class="cards">
        {#each partners as p (p.id)}<PartnerCard partner={p} playlists={lists[p.id] ?? []} progress={progress[p.id]} onchange={load} {say} />{/each}
      </ul>
    {:else}<p class="amp-help">No partners yet.</p>{/if}

    <div class="row">
      <button class="amp-btn" disabled={full} onclick={() => (adding = 'choose')}>Add a partner server…</button>
      {#if full}<span class="amp-help">This server already has {MAX_PARTNERS} partners. Unpair one to add another.</span>{/if}
    </div>
  {/if}
</section>

<Dialog open={adding === 'choose'} title="Add a partner server" onclose={() => (adding = null)}>
  <p>On one server, make an invite. On the other, paste it. Both need to reach each other on your network, or over Tailscale.</p>
  <div class="choices">
    <button onclick={makeInvite}><b>Make an invite here</b><small>Then paste it on the other server</small></button>
    <button onclick={() => (adding = 'join')}><b>Paste an invite</b><small>You made one on the other server</small></button>
  </div>
</Dialog>

<Dialog open={adding === 'invite'} title="Invite a partner" onclose={() => (adding = null)}>
  {#if !invite}<p>Making an invite…</p>
  {:else}
    <p>On the other server, open Settings → Partner servers → Add → <b>Paste an invite</b>, and paste this:</p>
    <div class="invite"><code>{inviteText(invite)}</code><button class="amp-btn small" onclick={copyInvite}>{copied ? 'Copied' : 'Copy'}</button></div>
    <p class="fine">Check that the other server shows this fingerprint: <b>{invite.fingerprint}</b>.</p>
  {/if}
  {#snippet actions()}<button class="amp-btn" onclick={() => (adding = null)}>Done</button>{/snippet}
</Dialog>

<Dialog open={adding === 'join'} title="Paste an invite" onclose={() => (adding = null)}>
  <label class="field"><span>Invite from the other server</span>
    <textarea class="amp-field" rows="3" bind:value={pasted} placeholder="AMP-PARTNER.…" aria-label="Invite from the other server"></textarea></label>
  {#if pasted && !parsed}<p class="warn">That isn't a partner invite. Copy the whole line starting with AMP-PARTNER.</p>{/if}
  <label class="field"><span>Call it</span><input class="amp-field" bind:value={joinName} placeholder="Office" aria-label="Name for the partner server" /></label>
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (adding = null)}>Cancel</button>
    <button class="amp-btn primary" disabled={!parsed || joining} onclick={join}>{joining ? 'Pairing…' : 'Pair'}</button>
  {/snippet}
</Dialog>

<style>
  .panel { background: var(--amp-panel); border-radius: var(--amp-radius-lg); padding: 18px; display: flex; flex-direction: column; gap: 12px; }
  h2 { margin: 0; font-size: 13px; letter-spacing: var(--amp-label-spacing); text-transform: uppercase; color: var(--amp-text-muted); }
  h3 { margin: 0 0 8px; font-size: 14px; }
  .cards, .inbox > ul { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 8px; }
  .inbox { padding: 12px; border-radius: var(--amp-radius); border: 1px solid var(--amp-warn); background: color-mix(in srgb, var(--amp-warn) 8%, transparent); }
  .inbox > ul > li { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; font-size: 13px; }
  .inbox > ul > li > div { flex: 1 1 220px; }
  .songs { margin: 4px 0 0; padding-left: 18px; font-size: 12px; color: var(--amp-text-dim); }
  .row { display: flex; gap: 10px; align-items: center; flex-wrap: wrap; }
  .note { margin: 0; padding: 10px 12px; border-radius: var(--amp-radius); background: color-mix(in srgb, var(--amp-info) 14%, transparent); font-size: 13px; }
  .choices { display: grid; grid-template-columns: 1fr 1fr; gap: 8px; margin-top: 12px; }
  .choices button { display: flex; flex-direction: column; gap: 4px; align-items: flex-start; text-align: left; padding: 14px; border-radius: var(--amp-radius); border: 1px solid var(--amp-border); background: var(--amp-raised-low); color: var(--amp-text); font: inherit; cursor: pointer; }
  .choices small { font-size: 12px; color: var(--amp-text-dim); }
  .invite { display: flex; gap: 8px; align-items: flex-start; }
  code { flex: 1; padding: 8px; border-radius: var(--amp-radius-sm); background: var(--amp-field); font-size: 12px; overflow-wrap: anywhere; user-select: all; max-height: 120px; overflow: auto; }
  .field { display: flex; flex-direction: column; gap: 4px; margin-top: 10px; font-size: 13px; }
  textarea { font: inherit; font-size: 12px; resize: vertical; }
  .fine { font-size: 12px; color: var(--amp-text-dim); }
  .warn { color: var(--amp-warn-soft); font-size: 13px; }
  .ghost { background: transparent; }
  .link { background: none; border: 0; padding: 0; font: inherit; color: var(--amp-accent); text-decoration: underline; cursor: pointer; }
  @media (max-width: 520px) { .choices { grid-template-columns: 1fr; } }
</style>
