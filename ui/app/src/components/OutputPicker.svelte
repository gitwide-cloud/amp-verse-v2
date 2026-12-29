<script lang="ts">
  // "This PC ▾" in the player bar (issue 360): where the audio plays. This computer's outputs come
  // from the Player; speakers, TVs and other AMP Verse devices come from Cast when it's installed.
  import { Dialog, Menu, type MenuItem } from '@amp/kit'
  import { isAndroidApp } from '../lib/safe-area'
  import { call } from '../lib/engine'
  import { installed } from '../lib/modules.svelte'

  import { clock } from '../lib/player.svelte'
  import { playbackSessions, type PlaybackSession } from '../lib/playbackSessions.svelte'

  let { showJoin = false }: { showJoin?: boolean } = $props()
  let choosing = $state(false)
  const transferAllowed = (s: PlaybackSession) => s.playing && s.canTransfer
  const sessionAction = $derived(playbackSessions.sessions.some(transferAllowed) ? 'Join / Transfer' : 'Join')
  function showSessions() {
    choosing = true
    void playbackSessions.refresh()
  }
  async function listenHere(s: PlaybackSession, transfer = false) {
    if (transfer) await playbackSessions.transfer(s)
    else await playbackSessions.join(s)
    if (!playbackSessions.error) choosing = false
  }

  interface Named { id: string, name: string }
  interface CastOut { id: string, name: string, active: boolean }
  let button: HTMLButtonElement | undefined = $state()
  let open = $state(false)
  let outs: Named[] = $state([])
  let device = $state('default')
  let casts: CastOut[] = $state([])
  let problem = $state('')

  let more = $state(false)
  const android = isAndroidApp()
  const localName = android ? 'This phone' : 'This PC'
  const label = (id: string) => id === 'default' ? localName : id === 'null' ? 'No sound' : outs.find(o => o.id === id)?.name ?? id
  const live = $derived(casts.filter(c => c.active))
  const shown = $derived(live.length ? (live.length === 1 ? live[0].name : `${live.length} devices`) : label(device))

  async function load() {
    problem = ''
    try {
      const [named, settings] = await Promise.all([
        call<Named[]>('player', 'outputs_named', {}).catch(async () => (await call<string[]>('player', 'outputs', {})).map(id => ({ id, name: id }))),
        call<{ device_id?: string | null, output?: string | null }>('player', 'settings', {}).catch(() => ({} as { device_id?: string | null })),
      ])
      outs = named.filter(o => o.id !== 'null'); device = settings.device_id ?? 'default'
    } catch (e) { problem = (e as Error).message }
    if (installed.has('cast')) casts = await call<CastOut[]>('cast', 'outputs', {}).catch(() => [])
  }
  $effect(() => { void load() })
  async function pick(id: string) {
    try { await call('player', 'set_output', { device_id: id }); device = id } catch (e) { problem = (e as Error).message }
  }
  async function cast(o: CastOut) {
    try { casts = o.active ? await call<CastOut[]>('cast', 'stop', { output: o.id }) : await call<CastOut[]>('cast', 'start', { outputs: [o.id] }) }
    catch (e) { problem = (e as Error).message }
  }
  const primary = (o: Named) => !android || o.id === 'default' || o.id === device ||
    o.name === 'Phone speaker' || o.name.includes('(Bluetooth)') || o.name.startsWith('USB audio:') || o.name.startsWith('Wired headphones')
  const extra = $derived(outs.filter(o => !primary(o)))
  const items = (): MenuItem[] => [
    ...outs.filter(primary).map((o, i) => ({ label: (device === o.id ? '✓ ' : '') + (o.id === 'default' ? android ? 'Automatic (Android)' : localName + ' (system default)' : o.name), hint: !android && i === 0 ? localName : undefined, onselect: () => pick(o.id) })),
    ...(extra.length ? [{ label: 'More audio outputs…', onselect: () => (more = true) }] : []),
    ...casts.map((c, i) => ({ label: (c.active ? '✓ ' : '') + c.name, hint: android ? 'Cast' : i === 0 ? 'Cast to' : undefined, divider: i === 0, onselect: () => cast(c) })),
    ...(playbackSessions.available && !(android && showJoin) ? [{ label: android ? 'Join another device' : sessionAction, divider: true, onselect: showSessions }] : []),
    ...(problem ? [{ label: problem, disabled: true, divider: true, onselect: () => {} }] : []),
  ]
</script>

<button class="out" bind:this={button} aria-haspopup="menu" aria-expanded={open} aria-label="Plays on {shown}. Change" onclick={() => { open = !open; if (open) void load() }}>
  {shown} ▾
</button>
{#if open && button}<Menu anchor={button} title="Play on" width={280} onclose={() => (open = false)} items={items()} />{/if}

{#if android}
  <Dialog open={more} title="More audio outputs" onclose={() => (more = false)}>
    <p class="amp-help">Additional routes reported by Android.</p>
    {#each extra as o}
      <button class="amp-btn" onclick={() => { more = false; void pick(o.id) }}>{o.name}</button>
    {/each}
  </Dialog>
{/if}
{#if showJoin && playbackSessions.available && (!android || playbackSessions.sessions.length > 0)}
  <button class="out join" aria-haspopup="dialog" onclick={showSessions}>{sessionAction}</button>
{/if}
<Dialog open={choosing} title="Playback on other devices" onclose={() => (choosing = false)}>
  <p class="amp-help">Join to listen here too.{#if playbackSessions.sessions.some(transferAllowed)} Transfer pauses the other device once playback starts here.{/if}</p>
  {#each playbackSessions.sessions as session (session.device)}
    <div class="session" role="group" aria-label={session.name}>
      <div><strong>{session.name}</strong> · {session.playing ? 'Playing' : 'Paused'} · {clock(session.seconds)}</div>
      <span>{session.title}{session.artist ? ' — ' + session.artist : ''}</span>
      <div class="actions">
        <button class="amp-btn primary" disabled={playbackSessions.busy} onclick={() => listenHere(session)}>Join</button>
        {#if transferAllowed(session)}
          <button class="amp-btn" disabled={playbackSessions.busy} onclick={() => listenHere(session, true)}>Transfer</button>
        {/if}
      </div>
    </div>
  {:else}
    {#if !playbackSessions.error}<p role="status">No other devices are playing music right now.</p>{/if}
  {/each}
  {#if playbackSessions.error}<p class="amp-error" role="alert">{playbackSessions.error}</p>{/if}
</Dialog>

<style>
  .join { flex: none; color: var(--amp-accent); }
  .session { display: grid; gap: 6px; padding-block: 10px; border-top: 1px solid var(--amp-line); overflow-wrap: anywhere; }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; }
  .out { height: 34px; padding: 0 12px; border-radius: 9px; border: 1px solid var(--amp-border); background: var(--amp-raised-low); color: var(--amp-text); font: 700 13px var(--amp-font); white-space: nowrap; cursor: pointer; max-width: 160px; overflow: hidden; text-overflow: ellipsis; }
  .out:hover { border-color: var(--amp-accent); }
</style>
