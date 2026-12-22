<script lang="ts">
  import { onMount } from 'svelte'
  import { Dialog, HoldButton, MenuButton, SearchField, type MenuItem } from '@amp/kit'
  import { call, listen, EngineError } from '../lib/engine'
  import { clock, player } from '../lib/player.svelte'

  interface Subscription { id: string, url: string, title: string, description: string, author: string, categories: string[], artwork: string, count: number }
  interface Episode { id: string, title: string, url: string, date: string, mime: string, description: string, duration: string }
  interface Item { episode: Episode, seconds: number, downloaded: boolean }

  let subs: Subscription[] = $state([])
  let selectedId: string | null = $state(null)
  let view: 'show' | 'downloads' = $state('show')
  let items: Item[] = $state([])
  let query = $state('')
  let status: 'loading' | 'ready' | 'missing' | 'error' = $state('loading')
  let problem = $state('')
  let note = $state('')
  let dialog: 'add' | 'remove' | null = $state(null)
  let url = $state('')
  let busy = $state(false)
  let progress: Record<string, number | null> = $state({})

  const selected = $derived(subs.find(s => s.id === selectedId) ?? null)

  async function loadSubs() {
    try {
      subs = await call<Subscription[]>('podcasts', 'list')
      status = 'ready'
      if (!selectedId || !subs.some(s => s.id === selectedId)) selectedId = subs[0]?.id ?? null
    } catch (e) {
      if (e instanceof EngineError && e.missing) status = 'missing'
      else { status = 'error'; problem = (e as Error).message }
    }
  }
  let ticket = 0
  async function loadItems() {
    const mine = ++ticket
    const q = query.trim() ? { query: query.trim() } : {}
    try {
      const got = view === 'downloads'
        ? await call<Item[]>('podcasts', 'downloads', q)
        : selectedId ? await call<Item[]>('podcasts', 'episodes', { id: selectedId, ...q }) : []
      if (mine === ticket) items = got
    } catch (e) { if (mine === ticket) note = (e as Error).message }
  }
  $effect(() => { view; selectedId; query; const t = setTimeout(loadItems, 150); return () => clearTimeout(t) })
  onMount(() => {
    void loadSubs()
    const a = listen(['podcasts.changed'], () => { void loadSubs(); void loadItems() })
    const b = listen(['podcasts.download'], ev => {
      const d = ev.data as { episode: string, bytes: number, total: number | null }
      progress[d.episode] = d.total ? d.bytes / d.total : null
    })
    return () => { a(); b() }
  })

  async function act(fn: () => Promise<unknown>) {
    busy = true; note = ''
    try { await fn() } catch (e) { note = (e as Error).message } finally { busy = false }
  }
  async function subscribe() {
    const u = url.trim(); if (!u) return
    await act(async () => {
      const s = await call<Subscription>('podcasts', 'subscribe', { url: u })
      dialog = null; url = ''; await loadSubs(); selectedId = s.id; view = 'show'
    })
  }
  function play(it: Item) {
    player.remember({ id: it.episode.id, title: it.episode.title, artist: selected?.title ?? 'Podcast', art: selected?.artwork || null, kind: 'episode' })
    return act(() => call('podcasts', 'play', { episode: it.episode.id }))
  }
  function download(it: Item) {
    progress[it.episode.id] = 0
    return act(() => call('podcasts', 'download', { episode: it.episode.id })).finally(() => { delete progress[it.episode.id]; void loadItems() })
  }
  const showMenu = (): MenuItem[] => [
    { label: 'Check for new episodes', onselect: () => act(() => call('podcasts', 'refresh', { id: selectedId })) },
    { label: 'Check all shows', onselect: () => act(() => call('podcasts', 'refresh', {})) },
    { label: 'Unsubscribe…', danger: true, divider: true, onselect: () => (dialog = 'remove') },
  ]
  const itemMenu = (it: Item): MenuItem[] => [
    { label: 'Play', onselect: () => play(it) },
    it.downloaded
      ? { label: 'Delete download', danger: true, divider: true, onselect: () => act(() => call('podcasts', 'delete_download', { episode: it.episode.id }).then(loadItems)) }
      : { label: 'Download', divider: true, onselect: () => download(it) },
    { label: 'Mark as played', onselect: () => act(() => call('podcasts', 'set_progress', { episode: it.episode.id, seconds: 1e7 }).then(loadItems)) },
    { label: 'Start over', onselect: () => act(() => call('podcasts', 'set_progress', { episode: it.episode.id, seconds: 0 }).then(loadItems)) },
  ]
  const date = (d: string) => { const t = Date.parse(d); return Number.isNaN(t) ? d : new Date(t).toLocaleDateString(undefined, { month: 'short', day: 'numeric', year: 'numeric' }) }
</script>

<main class="screen">
  <aside class="shows" aria-label="Podcasts">
    <div class="tools">
      <button class="amp-btn primary" onclick={() => { url = ''; dialog = 'add' }}>+ Subscribe</button>
      <button class="amp-btn" class:on={view === 'downloads'} aria-pressed={view === 'downloads'} onclick={() => (view = view === 'downloads' ? 'show' : 'downloads')}>Downloads</button>
    </div>
    {#if status === 'missing'}<p class="calm">The Podcasts engine isn't in this build.</p>
    {:else if status === 'error'}<p class="amp-error">{problem}</p>
    {:else if status === 'ready' && !subs.length}<div class="calm"><b>No podcasts yet.</b><p>Press + Subscribe and paste a show's RSS feed address.</p></div>{/if}
    <ul>
      {#each subs as s (s.id)}
        <li><button class:current={view === 'show' && s.id === selectedId} onclick={() => { selectedId = s.id; view = 'show' }}>
          {#if s.artwork}<img src={s.artwork} alt="" />{:else}<span class="art" aria-hidden="true">{s.title.slice(0, 1)}</span>{/if}
          <span class="st"><span class="name">{s.title}</span><span class="sub">{s.author || `${s.count} episodes`}</span></span>
        </button></li>
      {/each}
    </ul>
  </aside>

  <section class="episodes" aria-label={view === 'downloads' ? 'Downloads' : selected?.title ?? 'Episodes'}>
    {#if view === 'downloads' || selected}
      <header>
        <div class="head">
          <div class="amp-label">{view === 'downloads' ? 'SAVED FOR OFFLINE' : 'PODCAST'}</div>
          <h1 class="amp-display">{view === 'downloads' ? 'Downloads' : selected?.title}</h1>
          {#if view === 'show' && selected?.description}<p class="desc">{selected.description}</p>{/if}
        </div>
        {#if view === 'show'}<MenuButton label="Show options" title={selected?.title ?? "Podcast"} items={showMenu()} />{/if}
      </header>
      <SearchField bind:value={query} placeholder="Search episodes" label="Search episodes" />
      {#if note}<p class="amp-help" role="status">{note}</p>{/if}
      {#if !items.length}<p class="calm">{view === 'downloads' ? 'Nothing downloaded yet.' : 'No episodes found.'}</p>{/if}
      <ul class="rows">
        {#each items as it (it.episode.id)}
          {@const p = progress[it.episode.id]}
          <li>
            <button class="play" aria-label="Play {it.episode.title}" onclick={() => play(it)} disabled={busy}>▶</button>
            <div class="t">
              <div class="title">{it.episode.title}</div>
              <div class="sub">{date(it.episode.date)}{it.episode.duration ? ` · ${it.episode.duration}` : ''}{it.seconds > 0 ? ` · ${clock(it.seconds)} in` : ''}{it.downloaded ? ' · Downloaded' : ''}</div>
              {#if p !== undefined}<div class="dl" role="progressbar" aria-label="Downloading" aria-valuenow={p === null ? undefined : Math.round(p * 100)}><span style:width={p === null ? '30%' : `${p * 100}%`} class:unknown={p === null}></span></div>{/if}
            </div>
            <MenuButton label="Options for {it.episode.title}" title={it.episode.title} items={itemMenu(it)} size={36} tone="ghost" />
          </li>
        {/each}
      </ul>
    {/if}
  </section>
</main>

<Dialog open={dialog === 'add'} title="Subscribe to a podcast" onclose={() => (dialog = null)}>
  <label class="amp-help" for="pc-url">The show's RSS feed address</label>
  <input id="pc-url" class="amp-field" type="url" placeholder="https://…/feed.xml" bind:value={url} onkeydown={e => e.key === 'Enter' && subscribe()} />
  <p class="amp-help">Most podcast apps show this under Share → Copy RSS link.</p>
  {#if note && dialog === 'add'}<p class="amp-error">{note}</p>{/if}
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (dialog = null)}>Cancel</button>
    <button class="amp-btn primary" disabled={busy || !url.trim()} onclick={subscribe}>{busy ? 'Checking…' : 'Subscribe'}</button>
  {/snippet}
</Dialog>

<Dialog open={dialog === 'remove'} title="Unsubscribe" onclose={() => (dialog = null)}>
  <p>Unsubscribe from <b>{selected?.title}</b>? Episodes you downloaded stay in Downloads.</p>
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (dialog = null)}>Cancel</button>
    <HoldButton label="Hold to unsubscribe" done="Unsubscribed" onconfirm={() => act(async () => { await call('podcasts', 'unsubscribe', { id: selectedId }); dialog = null; selectedId = null; await loadSubs() })} />
  {/snippet}
</Dialog>

<style>
  .screen { flex: 1 1 600px; min-width: 0; display: flex; flex-wrap: wrap; align-items: flex-start; gap: 18px; padding: 20px; }
  .shows { flex: 1 1 260px; max-width: 340px; display: flex; flex-direction: column; gap: 12px; }
  .tools { display: flex; gap: 8px; }
  .amp-btn.on { background: var(--amp-selected); }
  ul { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 2px; }
  .shows button {
    width: 100%; display: flex; align-items: center; gap: 12px; padding: 8px; border: 0; border-radius: var(--amp-radius);
    background: none; color: var(--amp-text-soft); text-align: left; cursor: pointer; font: 15px var(--amp-font);
  }
  .shows button:hover { background: var(--amp-raised-low); }
  .shows button.current { background: var(--amp-selected); color: var(--amp-text); }
  .shows img, .art { width: 44px; height: 44px; border-radius: 8px; flex: none; object-fit: cover; }
  .art { display: grid; place-items: center; background: var(--amp-raised); font-weight: 800; }
  .st { min-width: 0; display: flex; flex-direction: column; }
  .name { font-weight: 700; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .sub { font-size: 12px; color: var(--amp-text-muted); }
  .episodes { flex: 999 1 420px; min-width: 0; background: var(--amp-panel); border-radius: var(--amp-radius-lg); padding: 20px; display: flex; flex-direction: column; gap: 12px; }
  header { display: flex; align-items: flex-start; gap: 12px; }
  .head { flex: 1; min-width: 0; }
  h1 { margin: 2px 0; font-size: 26px; }
  .desc { margin: 4px 0 0; color: var(--amp-text-muted); font-size: 13px; display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
  .rows li { display: flex; align-items: center; gap: 12px; padding: 10px 4px; border-top: 1px solid var(--amp-line); }
  .play { width: 38px; height: 38px; flex: none; border: 0; border-radius: 19px; background: var(--amp-raised); color: var(--amp-text); cursor: pointer; }
  .t { flex: 1; min-width: 0; }
  .title { font-weight: 600; }
  .dl { margin-top: 6px; height: 4px; border-radius: 2px; background: var(--amp-raised); overflow: hidden; }
  .dl span { display: block; height: 100%; background: var(--amp-accent); transition: width var(--amp-dur) var(--amp-ease-out); }
  .dl span.unknown { animation: slide 1.2s var(--amp-ease-in-out) infinite; }
  @keyframes slide { from { transform: translateX(-100%) } to { transform: translateX(340%) } }
  .calm { color: var(--amp-text-muted); padding: 8px 4px; }
  .calm p { margin: 4px 0 0; }
</style>
