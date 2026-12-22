<script lang="ts">
  // DJ⚡Ai: pick a playlist and a style, start; see what's playing, what's coming and guest requests.
  import { Pill } from '@amp/kit'
  import { call } from '../../lib/engine'
  import { dj, time } from '../../lib/dj.svelte'
  interface Summary { id: string, name: string, smart: boolean }
  const STYLES = [
    { id: 'hype', name: 'Hype', about: 'Builds energy and keeps it high' },
    { id: 'steady', name: 'Steady', about: 'Holds the room at an even level' },
    { id: 'chill', name: 'Chill', about: 'Smooth, low-key mixes' },
  ]
  let lists: Summary[] = $state([])
  let playlist = $state('')
  let style = $state('steady')
  let starting = $state(false)
  $effect(() => {
    call<Summary[]>('playlists', 'list').then(l => { lists = l; if (!playlist && l.length) playlist = l[0].id }).catch(() => {})
  })
  const plan = $derived(dj.plan)
  const title = (id: string | null | undefined) => (id && dj.songs[id]?.title) || 'Loading…'
  const artist = (id: string) => dj.songs[id]?.artist ?? ''
  // Seconds until each planned transition starts, from the deck that is playing now.
  const playingDeck = $derived(dj.state ? (['a', 'b'] as const).find(d => dj.state![d].playing && dj.state![d].song === plan?.current) : undefined)
  const now = $derived(playingDeck ? dj.state![playingDeck].seconds : null)

  async function start() {
    if (!playlist) return
    starting = true
    await dj.startAi(playlist, style)
    starting = false
  }
</script>

<section class="ai" aria-label="DJ⚡Ai automix">
  <header>
    <h2>DJ⚡Ai</h2>
    {#if plan?.running}
      <Pill tone="accent">Mixing</Pill>
      {#if plan.safe_mode}<Pill tone="warn">Safe mode</Pill>{/if}
      {#if dj.state?.manual}<Pill tone="info">You're mixing</Pill>{/if}
    {:else}<Pill>Off</Pill>{/if}
    <span class="grow"></span>
    {#if plan?.running}
      {#if dj.state?.manual}<button onclick={() => dj.handBack()}>Hand back to DJ⚡Ai</button>{/if}
      <button onclick={() => dj.skip()}>Mix in next now</button>
      <button class="stop" onclick={() => dj.stopAi()}>Stop</button>
    {/if}
  </header>

  {#if !plan?.running}
    <div class="setup">
      <label class="field"><span>Playlist</span>
        <select bind:value={playlist} disabled={!lists.length}>
          {#if !lists.length}<option value="">No playlists yet</option>{/if}
          {#each lists as l}<option value={l.id}>{l.name}{l.smart ? ' (smart)' : ''}</option>{/each}
        </select>
      </label>
      <div class="styles" role="radiogroup" aria-label="Energy style">
        {#each STYLES as s}
          <button role="radio" aria-checked={style === s.id} class:on={style === s.id} onclick={() => (style = s.id)} title={s.about}>
            <b>{s.name}</b><small>{s.about}</small>
          </button>
        {/each}
      </div>
      <button class="start" disabled={!playlist || starting} onclick={start}>{starting ? 'Starting…' : 'Start DJ⚡Ai'}</button>
    </div>
    <p class="hint">DJ⚡Ai mixes the playlist on these decks. Touch any control to take over; it waits until you hand back.</p>
  {:else}
    <div class="plan">
      <div class="now"><small>Now</small><b>{title(plan.current)}</b><span>{plan.current ? artist(plan.current) : ''}</span></div>
      <ol>
        {#each plan.next.slice(0, 4) as t, i (t.song + i)}
          <li>
            <span class="when">{i === 0 && now != null ? (t.at_seconds > now ? `in ${time(t.at_seconds - now)}` : 'mixing') : 'then'}</span>
            <div><b>{title(t.song)}</b><span>{artist(t.song)}{t.request ? ' · requested' : ''}</span></div>
            <small>{Math.round(t.duration)} s blend</small>
          </li>
        {:else}<li class="empty">Picking the next song…</li>{/each}
      </ol>
    </div>
  {/if}

  {#if dj.requests.length}
    <h3>Requests</h3>
    <ul class="requests">
      {#each dj.requests as r (r.id)}
        <li>
          <div><b>{title(r.song)}</b><span>{artist(r.song)} · from {r.from}</span></div>
          <button onclick={() => dj.request('play_next', r.id)}>Play next</button>
          <button onclick={() => dj.request('mix_now', r.id)}>Mix now</button>
          <button class="ghost" onclick={() => dj.request('remove_request', r.id)}>Remove</button>
          <button class="ghost danger" onclick={() => dj.block(r.from)} title="Ignore further requests from this guest">Block guest</button>
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  .ai { display: flex; flex-direction: column; gap: 12px; padding: 14px; border-radius: var(--amp-radius-lg); background: var(--amp-panel); border: 1px solid var(--amp-line); }
  header { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  h2 { margin: 0; font-size: 16px; }
  h3 { margin: 4px 0 0; font-size: 13px; color: var(--amp-text-soft); }
  .grow { flex: 1; }
  button { font: inherit; font-size: 13px; font-weight: 600; padding: 8px 12px; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-raised-low); color: var(--amp-text); cursor: pointer; }
  button:disabled { opacity: .45; cursor: default; }
  .stop { border-color: var(--amp-danger); color: var(--amp-danger-soft); }
  .start { background: var(--amp-accent); color: var(--amp-on-accent); border-color: var(--amp-accent); }
  .setup { display: flex; gap: 12px; align-items: flex-end; flex-wrap: wrap; }
  .field { display: flex; flex-direction: column; gap: 4px; font-size: 12px; color: var(--amp-text-dim); min-width: 200px; flex: 1; }
  select { font: inherit; font-size: 14px; padding: 8px 10px; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-field); color: var(--amp-text); }
  .styles { display: flex; gap: 6px; flex-wrap: wrap; }
  .styles button { display: flex; flex-direction: column; align-items: flex-start; gap: 1px; text-align: left; }
  .styles small { font-weight: 400; font-size: 11px; color: var(--amp-text-dim); }
  .styles button.on { border-color: var(--amp-accent); background: var(--amp-selected); }
  .styles button.on b { color: var(--amp-accent); }
  .hint { margin: 0; font-size: 12px; color: var(--amp-text-dim); }
  .plan { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 2fr); gap: 12px; }
  .now, li > div { display: flex; flex-direction: column; min-width: 0; }
  .now { padding: 10px; border-radius: var(--amp-radius); background: var(--amp-bg); }
  .now small, .when { font-size: 11px; text-transform: uppercase; letter-spacing: .06em; color: var(--amp-text-dim); }
  b, li span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .now span, li span, li small { font-size: 12px; color: var(--amp-text-dim); }
  ol, ul { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 4px; }
  ol li, ul li { display: flex; align-items: center; gap: 10px; padding: 6px 8px; border-radius: var(--amp-radius-sm); background: var(--amp-bg); }
  ol li > div, ul li > div { flex: 1; }
  .when { width: 64px; flex: none; font-variant-numeric: tabular-nums; }
  .ghost { background: transparent; }
  .danger { color: var(--amp-danger-soft); }
  .empty { color: var(--amp-text-dim); font-size: 13px; }
  @media (max-width: 720px) { .plan { grid-template-columns: 1fr; } ul li { flex-wrap: wrap; } }
</style>
