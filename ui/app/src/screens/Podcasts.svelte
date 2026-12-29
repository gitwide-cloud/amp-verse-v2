<script lang="ts">
  import BookNotes from '../components/BookNotes.svelte'
  import MeBadge from '../components/MeBadge.svelte'
  import OutputPicker from '../components/OutputPicker.svelte'
  import ResumePlayback from '../components/ResumePlayback.svelte'
  // Podcasts, laid out like the "Podcasts" mockup: Continue cards on top, your shows as tiles on the left,
  // the chosen show's episodes on the right (Discover and Downloads open there too, from the ☰ menu).
  // Episodes play through the Player; the shared player bar sits underneath (App shows it).
  import { onMount } from 'svelte'
  import { Dialog, HoldButton, Icon, MenuButton, SearchField, type MenuItem } from '@amp/kit'
  import { call, listen, EngineError } from '../lib/engine'
  import { clock, player } from '../lib/player.svelte'
  import { tileColor } from '../lib/library'

  interface Sub { id: string, url: string, title: string, description: string, author: string, categories: string[], artwork: string, count: number, funding?: { url: string, label: string }[] }
  interface Episode { id: string, title: string, url: string, date: string, mime: string, description: string, duration: string }
  interface Item { episode: Episode, seconds: number, downloaded: boolean, show?: Sub }
  interface Found { title: string, author: string, artwork: string, url: string, reason?: string, category?: string }

  // What the right-hand panel shows: a show's episodes, Discover, or Downloads.
  type View = 'show' | 'discover' | 'downloads'
  let view: View = $state('show')
  let all: Item[] = $state([])
  let subs: Sub[] = $state([])
  let fresh: Item[] = $state([])
  let downloads: Item[] = $state([])
  let show: Sub | null = $state(null)
  let showItems: Item[] = $state([])
  let query = $state('')
  let found: Found[] = $state([])
  let suggested: Found[] = $state([])
  let discoverNote = $state('')
  let phase: 'loading' | 'ready' | 'missing' | 'error' = $state('loading')
  let note = $state('')
  let busy = $state(false)
  let progress: Record<string, number | null> = $state({})
  let dialog: 'url' | 'remove' | 'settings' | null = $state(null)
  // Skip ads: off by default, globally and per show (#24). The engine jumps over ads during playback; files aren't changed.
  type ShowSkip = 'default' | 'on' | 'off'
  let skipAds = $state(false)
  let showSkip: ShowSkip = $state('default')
  let settingsNote = $state('')
  async function loadSettings() {
    try { skipAds = (await call<{ skip_ads?: boolean }>('podcasts', 'settings')).skip_ads ?? false; settingsNote = '' }
    catch (e) { if (notYet(e)) settingsNote = 'Skip ads arrives with the next Podcasts update.' }
  }
  async function setSkipAds(on: boolean) {
    try { await call('podcasts', 'set_settings', { skip_ads: on }); settingsNote = '' }
    catch (e) { skipAds = !on; settingsNote = notYet(e) ? 'Skip ads arrives with the next Podcasts update.' : (e as Error).message }
  }
  async function loadShowSkip(id: string) {
    showSkip = (await call<{ skip_ads?: ShowSkip }>('podcasts', 'show_settings', { id }).catch(() => ({} as { skip_ads?: ShowSkip }))).skip_ads ?? 'default'
  }
  const skipLabel = (v: ShowSkip) => v === 'default' ? `Use default (${skipAds ? 'on' : 'off'})` : v === 'on' ? 'On' : 'Off'
  let url = $state('')
  let brokenArt = $state.raw(new Set<string>())
  function cover(src?: string) {
    if (!src || brokenArt.has(src)) return null
    try {
      const u = new URL(src)
      return u.protocol === 'https:' && !u.username && !u.password ? src : null
    } catch { return null }
  }

  const notYet = (e: unknown) => e instanceof EngineError && (e.code === 'not_implemented' || e.code === 'not_found' || e.code === 'bad_params')
  const subById = (id: string) => subs.find(s => s.id === id)

  let refreshError = $state('')
  let refreshId = 0
  async function refreshAll(cachedFirst = false) {
    const id = ++refreshId
    refreshError = ''
    for (const cached of cachedFirst ? [true, false] : [false]) {
      try {
        // An empty search reads all subscriptions through the local profile mirror.
        const rows = await call<(Sub & {recent?: Item[]})[]>('podcasts', 'list', cached ? {query: '', preview: true} : {preview: true})
        if (id !== refreshId) return
        if (cached && !rows.length) continue
        const lists = await Promise.all(rows.map(async ({ recent, ...s }) =>
          (recent ?? await call<Item[]>('podcasts', 'episodes', { id: s.id })).slice(0, 10).map(it => ({ ...it, show: s }))))
        if (id !== refreshId) return
        subs = rows
        all = lists.flat()
        fresh = all.filter(isNew).sort((a, b) => Date.parse(b.episode.date) - Date.parse(a.episode.date)).slice(0, 60)
        phase = 'ready'
        if (show && !subs.some(s => s.id === show?.id)) { show = null; showItems = [] }
        if (!show && subs.length && view === 'show') void openShow(subs[0])
        if (!subs.length) { view = 'discover'; tab = 'discover' }
        await loadDownloads()
        if (id !== refreshId) return
      } catch (e) {
        if (id !== refreshId) return
        if (e instanceof EngineError && e.missing) { phase = 'missing'; return }
        if (cached) continue
        if (e instanceof EngineError && e.code === 'denied') {
          subs = []; fresh = []; all = []; downloads = []; show = null; showItems = []
        }
        phase = 'error'
        refreshError = (e as Error).message
      }
    }
  }
  async function loadDownloads() { downloads = await call<Item[]>('podcasts', 'downloads').catch(() => []) }
  async function openShow(s: Sub) { show = s; view = 'show'; void loadShowSkip(s.id); showItems = await call<Item[]>('podcasts', 'episodes', { id: s.id }).catch(() => []) }
  async function loadSuggested() {
    try { suggested = await call<Found[]>('podcasts', 'suggested'); discoverNote = '' }
    catch (e) { suggested = []; if (notYet(e)) discoverNote = 'Suggestions and search arrive with the next Podcasts update. Meanwhile, add a show by its RSS link.' }
  }
  async function search() {
    const q = query.trim(); if (!q) { found = []; return }
    try { found = await call<Found[]>('podcasts', 'search', { query: q }); discoverNote = '' }
    catch (e) { found = []; if (notYet(e)) discoverNote = 'Search arrives with the next Podcasts update. Meanwhile, add a show by its RSS link.'; else discoverNote = (e as Error).message }
  }

  onMount(() => {
    void refreshAll(true).then(loadSuggested); void loadSettings()
    const a = listen(['podcasts.changed', 'podcasts.new'], () => { void refreshAll(); if (show) void openShow(show) })
    const b = listen(['podcasts.download'], ev => { const d = ev.data as { episode: string, bytes: number, total: number | null }; progress[d.episode] = d.total ? d.bytes / d.total : null })
    return () => { refreshId++; a(); b() }
  })
  $effect(() => { query; const t = setTimeout(search, 300); return () => clearTimeout(t) })

  async function act(fn: () => Promise<unknown>, done = '') { busy = true; note = ''; try { await fn(); note = done } catch (e) { note = notYet(e) ? 'That arrives with the next Podcasts update.' : (e as Error).message } finally { busy = false } }
  function play(it: Item) {
    const s = it.show ?? (showItems.some(item => item.episode.id === it.episode.id) ? show : undefined)
    player.remember({ id: it.episode.id, title: it.episode.title, artist: s?.title ?? 'Podcast', art: cover(s?.artwork), kind: 'episode', showId: s?.id })
    return act(() => call('podcasts', 'play', { episode: it.episode.id }))
  }
  function download(it: Item) { progress[it.episode.id] = 0; return act(() => call('podcasts', 'download', { episode: it.episode.id })).finally(() => { delete progress[it.episode.id]; void loadDownloads() }) }
  async function subscribe(feed: string) {
    await act(async () => { const s = await call<Sub>('podcasts', 'subscribe', { url: feed }); dialog = null; url = ''; await refreshAll(); await openShow(s) }, 'Subscribed.')
  }
  const itemMenu = (it: Item): MenuItem[] => [
    { label: 'Play', onselect: () => play(it) },
    { label: 'Play next', hint: 'Podcast up next', onselect: () => act(() => call('podcasts', 'queue', { episode: it.episode.id, position: 'next' }), 'Plays next.') },
    it.downloaded
      ? { label: 'Delete download', danger: true, divider: true, onselect: () => act(() => call('podcasts', 'delete_download', { episode: it.episode.id }).then(loadDownloads)) }
      : { label: 'Download', divider: true, onselect: () => download(it) },
    { label: 'Mark as played', onselect: () => act(() => call('podcasts', 'set_progress', { episode: it.episode.id, seconds: 1e7 }).then(() => refreshAll())) },
    { label: 'Start over', onselect: () => act(() => call('podcasts', 'set_progress', { episode: it.episode.id, seconds: 0 }).then(() => refreshAll())) },
  ]
  const showMenu = (): MenuItem[] => [
    { label: 'Check for new episodes', onselect: () => act(() => call('podcasts', 'refresh', { id: show!.id }).then(() => openShow(show!)), 'Up to date.') },
    { label: 'Skip ads', hint: skipLabel(showSkip), children: (['default', 'on', 'off'] as ShowSkip[]).map(v => ({
      label: `${skipLabel(v)}${showSkip === v ? '  ✓' : ''}`,
      onselect: () => act(async () => { await call('podcasts', 'set_show_settings', { id: show!.id, skip_ads: v }); showSkip = v }, `Skip ads for this show: ${skipLabel(v)}.`),
    })) },
    { label: 'Unsubscribe…', danger: true, divider: true, onselect: () => (dialog = 'remove') },
  ]
  // Episode length in seconds from the feed's duration ("52:10", "1:04:00" or "3130").
  const secs = (d: string) => { if (!d) return 0; const p = d.split(':').map(Number); return p.some(Number.isNaN) ? 0 : p.reduce((a, b) => a * 60 + b, 0) }
  const played = (it: Item) => { const d = secs(it.episode.duration); return it.seconds >= 1e6 || (d > 0 && it.seconds >= d - 30) }
  const isNew = (it: Item) => it.seconds < 5 && Date.now() - Date.parse(it.episode.date) < 30 * 864e5
  const part = (it: Item) => { const d = secs(it.episode.duration); return played(it) ? 1 : d ? Math.min(1, it.seconds / d) : 0 }
  const left = (it: Item) => { const d = secs(it.episode.duration); return d ? `${Math.max(1, Math.round((d - it.seconds) / 60))} min left` : `${clock(it.seconds)} in` }
  const minutes = (d: string) => { const n = secs(d); return !n ? d : n >= 3600 ? `${Math.floor(n / 3600)} h ${Math.round((n % 3600) / 60)} min` : `${Math.round(n / 60)} min` }
  // Continue: episodes started but not finished, the most recent first.
  const going = $derived(all.filter(it => it.seconds >= 5 && !played(it)).sort((a, b) => Date.parse(b.episode.date) - Date.parse(a.episode.date)).slice(0, 2))
  const newFor = (id: string) => fresh.filter(it => it.show?.id === id).length
  const status = (it: Item): { text: string, tone: string } | null => {
    const p = progress[it.episode.id]
    if (p !== undefined) return { text: p === null ? 'Downloading' : `Downloading ${Math.round(p * 100)}%`, tone: 'info' }
    if (played(it)) return { text: 'Played', tone: 'muted' }
    if (it.downloaded) return { text: 'Downloaded', tone: 'ok' }
    if (isNew(it)) return { text: 'New', tone: 'accent' }
    return null
  }
  const topMenu = (): MenuItem[] => [
    { label: 'Add by RSS link…', onselect: () => { url = ''; dialog = 'url' } },
    { label: 'Discover podcasts', onselect: () => { view = 'discover'; show = null } },
    { label: 'Downloads', hint: downloads.length ? `${downloads.length}` : undefined, onselect: () => { view = 'downloads'; show = null } },
    { label: 'Check all for new episodes', divider: true, onselect: () => act(() => call('podcasts', 'refresh', {}).then(() => refreshAll()), 'Up to date.') },
    { label: 'Settings…', onselect: () => { void loadSettings(); dialog = 'settings' } },
  ]
  // Issue 360 layout: Overview (hero, Continue row, New | Downloaded) plus a tab per list.
  type Tab = 'overview' | 'new' | 'downloads' | 'shows' | 'discover'
  let tab: Tab = $state('overview')
  const TABS: { id: Tab, name: string }[] = [
    { id: 'overview', name: 'Overview' }, { id: 'new', name: 'New episodes' }, { id: 'downloads', name: 'Downloads' },
    { id: 'shows', name: 'Shows' }, { id: 'discover', name: 'Discover' },
  ]
  function goTab(t: Tab) { tab = t; if (t === 'discover') { view = 'discover'; show = null } else if (t === 'downloads') { view = 'downloads' } else if (t === 'shows') { if (!show && subs[0]) void openShow(subs[0]); view = 'show' } }
  const continuing = $derived(all.filter(it => it.seconds >= 5 && !played(it)).sort((a, b) => Date.parse(b.episode.date) - Date.parse(a.episode.date)))
  const hero = $derived(continuing[0] ?? null)
  let rowStart = $state(0)
  const ROW = 5
  const expires = (it: Item) => { const v = (it as Item & { expires_at?: string | number | null }).expires_at; const t = v == null ? NaN : typeof v === 'number' ? v * (v < 1e12 ? 1000 : 1) : Date.parse(v); return Number.isNaN(t) ? null : t }
  const expiryText = (t: number) => { const days = Math.ceil((t - Date.now()) / 864e5); return days <= 1 ? 'Tomorrow' : new Date(t).toLocaleDateString(undefined, { month: 'short', day: 'numeric' }) }
  const expiring = $derived(downloads.map(it => ({ it, t: expires(it) })).filter(x => x.t !== null).sort((a, b) => a.t! - b.t!).map(x => x.it))
  const date = (d: string) => { const t = Date.parse(d); return Number.isNaN(t) ? d : new Date(t).toLocaleDateString(undefined, { month: 'short', day: 'numeric' }) }
</script>

{#snippet art(s: Sub | Found | undefined, cls: string)}
  {@const src = cover(s?.artwork)}
  {#if src}
    <img class={cls} {src} alt="" referrerpolicy="no-referrer" loading="lazy" decoding="async"
      onerror={() => { brokenArt = new Set(brokenArt).add(src) }} />
  {:else}
    <span class="{cls} ph" style:background={tileColor(s?.url ?? '?')} aria-hidden="true">{(s?.title ?? '?').slice(0, 1)}</span>
  {/if}
{/snippet}

{#snippet episode(it: Item, withShow: boolean)}
  {@const st = status(it)}
  <li class="ep" class:now={player.song === it.episode.id} class:done={played(it)}>
    <button class="play" aria-label="Play {it.episode.title}" onclick={() => play(it)} disabled={busy}><Icon name="play" size={14} /></button>
    {#if withShow}{@render art(it.show, 'mini')}{/if}
    <div class="t">
      <div class="title">{it.episode.title}</div>
      <div class="sub">{withShow && it.show ? `${it.show.title} · ` : ''}{date(it.episode.date)}{it.episode.duration ? ` · ${minutes(it.episode.duration)}` : ''}</div>
      <div class="bar" aria-hidden="true"><span style:width="{part(it) * 100}%"></span></div>
    </div>
    {#if expires(it) !== null}<span class="pill warn">{expiryText(expires(it)!)}</span>{:else if st}<span class="pill {st.tone}">{st.text}</span>{/if}
    <MenuButton label="Options for {it.episode.title}" title={it.episode.title} items={itemMenu(it)} size={36} tone="ghost" />
  </li>
{/snippet}

{#snippet card(f: Found)}
  <li class="card">
    {@render art(f, 'art')}
    <div class="ct"><div class="title">{f.title}</div><div class="sub">{f.reason ?? f.author}</div></div>
    <button class="amp-btn small primary" disabled={busy || subs.some(s => s.url === f.url)} onclick={() => subscribe(f.url)}>{subs.some(s => s.url === f.url) ? 'Following' : 'Follow'}</button>
  </li>
{/snippet}

<main class="pod">
  <header class="head">
    <div class="titles"><h1>Podcasts</h1></div>
    <label class="psearch"><svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="11" cy="11" r="7" /><path d="M20 20l-4-4" /></svg>
      <input type="search" bind:value={query} placeholder="Search podcasts" aria-label="Search podcasts" onkeydown={e => { if (e.key === 'Enter') { goTab('discover'); void search() } }} /></label>
    <MenuButton label="Podcast options" title="Podcasts" items={topMenu} />
    <MeBadge size={30} withName />
  </header>
  <nav class="tabs" aria-label="Podcast sections">
    {#each TABS as t}<button class:on={tab === t.id} aria-current={tab === t.id ? 'page' : undefined} onclick={() => goTab(t.id)}>{t.name}{#if t.id === 'new' && fresh.length} <span class="count">{fresh.length}</span>{/if}</button>{/each}
  </nav>
  {#if player.now?.kind === 'episode'}<BookNotes />{/if}
  {#if phase === 'ready'}<ResumePlayback owner="podcasts" title={id => all.find(it => it.episode.id === id)?.episode.title} />{/if}
  {#if note}<p class="amp-help" role="status">{note}</p>{/if}
  {#if phase === 'loading'}<p role="status">Loading podcasts…</p>{/if}
  {#if refreshError}<p role="alert">{refreshError} {subs.length ? 'Showing saved episodes.' : ''} <button class="link" onclick={() => refreshAll(true)}>Try again</button></p>{/if}
  {#if phase === 'missing'}<p class="calm">The Podcasts add-on isn't installed.</p>{/if}

  {#if tab === 'overview'}
    {#if hero}
      {@const src = cover(hero.show?.artwork)}
      <section class="hero" aria-label="Continue listening" style:--tint={tileColor(hero.show?.url ?? '?')}>
        <svg class="waves" viewBox="0 0 400 200" preserveAspectRatio="none" aria-hidden="true">
          {#each [0, 1, 2, 3, 4] as i}<path d="M0 {120 + i * 8} C 80 {60 + i * 14}, 160 {180 - i * 10}, 240 {110 + i * 6} S 360 {70 + i * 12}, 400 {120 + i * 4}" />{/each}
        </svg>
        {#if src}<img class="hart-big" {src} alt="" referrerpolicy="no-referrer" />{:else}{@render art(hero.show, 'hart-big')}{/if}
        <div class="ht">
          <span class="kicker">Continue listening</span>
          <h2 class="htitle">{hero.episode.title}</h2>
          <div class="sub">{hero.show?.title ?? 'Podcast'} · {date(hero.episode.date)}</div>
          <div class="hbar"><div class="bar"><span style:width="{part(hero) * 100}%"></span></div><span class="sub">{left(hero)}</span></div>
          <div class="hact"><button class="amp-btn primary" disabled={busy} onclick={() => play(hero)}>▶ Resume</button>
            <span class="pon">Play on <OutputPicker /></span>
            <span class="where">{hero.downloaded ? 'Same spot on all your devices · downloaded on this device' : 'Same spot on all your devices'}</span></div>
        </div>
      </section>
    {/if}
    {#if continuing.length > 1 || (!hero && fresh.length)}
      {@const row = (continuing.length > 1 ? continuing.slice(1) : fresh)}
      <section aria-label="Continue">
        <div class="rowhead"><h3>{continuing.length > 1 ? 'Continue listening' : 'New for you'}</h3>
          <span class="pager"><button aria-label="Back" disabled={rowStart === 0} onclick={() => (rowStart = Math.max(0, rowStart - ROW))}>‹</button>
            <button aria-label="More" disabled={rowStart + ROW >= row.length} onclick={() => (rowStart += ROW)}>›</button></span></div>
        <ul class="covers">
          {#each row.slice(rowStart, rowStart + ROW) as it (it.episode.id)}
            {@const t = expires(it)}
            <li><button class="cv" onclick={() => play(it)} aria-label="Play {it.episode.title}">
              <span class="cvart">{@render art(it.show, 'timg')}<span class="cvbadge" class:exp={t !== null}>{t !== null ? `Expires ${expiryText(t)}` : it.seconds >= 5 ? left(it).replace(' min left', 'm left') : 'New'}</span></span>
              <span class="bar"><span style:width="{part(it) * 100}%"></span></span>
              <b class="cvt">{it.episode.title}</b><small>{it.show?.title ?? 'Podcast'}</small>
            </button></li>
          {/each}
        </ul>
      </section>
    {/if}
    <div class="cols">
      <section class="panel col" aria-label="New episodes">
        <div class="rowhead"><h3>New episodes</h3><button class="link" onclick={() => goTab('new')}>View all ›</button></div>
        {#if phase === 'ready' && !fresh.length}<p class="calm">Nothing new. {subs.length ? 'Shows are checked for new episodes on their own.' : 'Follow some shows in Discover.'}</p>{/if}
        <ul class="list">{#each fresh.slice(0, 6) as it (it.episode.id)}{@render episode(it, true)}{/each}</ul>
      </section>
      <section class="panel col" aria-label={expiring.length ? 'Expiring soon' : 'Downloads'}>
        <div class="rowhead"><h3>{expiring.length ? 'Expiring soon' : 'Downloads'}</h3><button class="link" onclick={() => goTab('downloads')}>View all ›</button></div>
        {#if phase === 'ready' && !downloads.length}<p class="calm">Nothing downloaded. Choose Download from an episode's ☰ menu.</p>{/if}
        <ul class="list">{#each (expiring.length ? expiring : downloads).slice(0, 6) as it (it.episode.id)}{@render episode({ ...it, show: it.show ?? subById((it as Item & { show_id?: string }).show_id ?? '') }, true)}{/each}</ul>
      </section>
    </div>
    {#if phase === 'ready' && !subs.length}
      <div class="calm"><b>No shows yet.</b><p>Find some in <button class="link" onclick={() => goTab('discover')}>Discover</button>, or add one by its RSS link.</p></div>
    {/if}
  {:else if tab === 'new'}
    <section class="panel right" aria-label="New episodes">
      {#if phase === 'ready' && !fresh.length}<p class="calm">No new episodes.</p>{/if}
      <ul class="list" data-part="list">{#each fresh as it (it.episode.id)}{@render episode(it, true)}{/each}</ul>
    </section>
  {:else}
  <div class="split">
    <aside class="shows" aria-label="Your shows">
      {#if phase === 'ready' && !subs.length}
        <div class="calm"><b>No shows yet.</b><p>Find some in Discover, or add one by its RSS link.</p></div>
      {/if}
      <ul class="grid" data-part="card">
        {#each subs as s (s.id)}
          {@const n = newFor(s.id)}
          <li><button class="tile" class:cur={view === 'show' && show?.id === s.id} onclick={() => openShow(s)} aria-label="{s.title}{n ? `, ${n} new` : ''}">
            <span class="tart">{@render art(s, 'timg')}{#if n}<span class="badge">{n} new</span>{/if}</span>
            <span class="tname">{s.title}</span>
          </button></li>
        {/each}
      </ul>
      {#if subs.length}<button class="amp-btn small more" onclick={() => { view = 'discover'; show = null }}>Discover more</button>{/if}
    </aside>

    <section class="panel right" aria-label={view === 'show' && show ? show.title : view === 'discover' ? 'Discover' : 'Downloads'}>
      {#if view === 'show' && show}
        <div class="rhead">
          {@render art(show, 'hart')}
          <div class="t">
            <h2>{show.title}</h2>
            <div class="sub">{show.author || 'Unknown host'} · {show.count} episodes</div>
          </div>
          {#if show.funding?.[0]}<a class="amp-btn small" href={show.funding[0].url} target="_blank" rel="noopener noreferrer">♥ {show.funding[0].label || 'Support'}</a>{/if}
          <MenuButton label="Show options" title={show.title} items={showMenu()} size={40} />
        </div>
        {#if show.description}<p class="desc">{show.description}</p>{/if}
        <ul class="list" data-part="list">{#each showItems as it (it.episode.id)}{@render episode(it, false)}{/each}</ul>
      {:else if view === 'downloads'}
        <div class="rhead"><div class="t"><h2>Downloads</h2><div class="sub">Episodes kept for offline</div></div><button class="amp-btn small" onclick={() => { view = 'show'; if (subs[0]) void openShow(subs[0]) }}>Done</button></div>
        {#if phase === 'ready' && !downloads.length}<p class="calm">Nothing downloaded. Choose Download from an episode's ☰ menu.</p>{/if}
        <ul class="list" data-part="list">{#each downloads as it (it.episode.id)}{@render episode({ ...it, show: undefined }, false)}{/each}</ul>
      {:else}
        <div class="rhead"><div class="t"><h2>Discover</h2><div class="sub">Find shows to follow</div></div>{#if subs.length}<button class="amp-btn small" onclick={() => { if (subs[0]) void openShow(subs[0]) }}>Done</button>{/if}</div>
        <div class="search"><SearchField bind:value={query} placeholder="Search podcasts" label="Search podcasts" /></div>
        {#if discoverNote}<p class="amp-help">{discoverNote}</p>{/if}
        {#if found.length}<h3>Results</h3><ul class="cards" data-part="card">{#each found as f (f.url)}{@render card(f)}{/each}</ul>{/if}
        {#if !query.trim()}
          <h3>Suggested for you</h3>
          {#if suggested.length}<ul class="cards" data-part="card">{#each suggested as f (f.url)}{@render card(f)}{/each}</ul>
          {:else}<p class="calm">Follow a few shows and suggestions based on what you listen to show up here.</p>{/if}
        {/if}
      {/if}
    </section>
  </div>
  {/if}
</main>

<Dialog open={dialog === 'url'} title="Add a podcast by RSS link" onclose={() => (dialog = null)}>
  <label class="amp-help" for="pc-url">The show's RSS feed address</label>
  <input id="pc-url" class="amp-field" type="url" placeholder="https://…/feed.xml" bind:value={url} onkeydown={e => e.key === 'Enter' && subscribe(url.trim())} />
  <p class="amp-help">Most podcast apps show this under Share → Copy RSS link.</p>
  {#if note && dialog === 'url'}<p class="amp-error">{note}</p>{/if}
  {#snippet actions()}<button class="amp-btn" onclick={() => (dialog = null)}>Cancel</button>
    <button class="amp-btn primary" disabled={busy || !url.trim()} onclick={() => subscribe(url.trim())}>{busy ? 'Checking…' : 'Subscribe'}</button>{/snippet}
</Dialog>
<Dialog open={dialog === 'settings'} title="Podcast settings" onclose={() => (dialog = null)}>
  <label class="check"><input type="checkbox" bind:checked={skipAds} onchange={() => setSkipAds(skipAds)} /> Skip ads</label>
  <p class="amp-help">Jumps over ads it can find: sponsor chapters, and ads repeated across episodes. Off by default. You can change it per show from the show's ☰ menu. Downloaded files aren't changed, and you can undo each skip.</p>
  <p class="amp-help">Shows rely on ads. If you skip them, consider the show's Support link.</p>
  {#if settingsNote}<p class="amp-help" role="status">{settingsNote}</p>{/if}
  {#snippet actions()}<button class="amp-btn primary" onclick={() => (dialog = null)}>Done</button>{/snippet}
</Dialog>
<Dialog open={dialog === 'remove'} title="Unsubscribe" onclose={() => (dialog = null)}>
  <p>Unsubscribe from <b>{show?.title}</b>? Episodes you downloaded stay in Downloads.</p>
  {#snippet actions()}<button class="amp-btn" onclick={() => (dialog = null)}>Cancel</button>
    <HoldButton label="Hold to unsubscribe" done="Unsubscribed" onconfirm={() => act(async () => { await call('podcasts', 'unsubscribe', { id: show!.id }); dialog = null; show = null; await refreshAll() })} />{/snippet}
</Dialog>

<style>
  /* Issue 360 Podcasts mockup: title, search and profile in one row. */
  .head { align-items: center !important; }
  .psearch { margin-left: auto; height: 38px; width: 300px; max-width: 40vw; border-radius: 10px; border: 1px solid var(--amp-border); display: flex; align-items: center; gap: 8px; padding: 0 12px; box-sizing: border-box; color: var(--amp-text-dim); }
  .psearch svg { width: 16px; height: 16px; fill: none; stroke: currentColor; stroke-width: 2; stroke-linecap: round; }
  .psearch input { flex: 1; min-width: 0; border: 0; background: none; color: var(--amp-text); font: inherit; font-size: 14px; outline: none; }
  .pon { display: inline-flex; align-items: center; gap: 6px; font-size: 13px; color: var(--amp-text-soft); }
  @media (max-width: 720px) { .psearch { display: none; } }
  .pod { flex: 1 1 600px; min-width: 0; box-sizing: border-box; padding: 24px 24px 32px; display: flex; flex-direction: column; gap: 16px; }
  .pod > :global(*) { flex: none; }
  .head { display: flex; align-items: flex-start; gap: 10px; }
  .head .titles { flex: 1; min-width: 0; }
  h1 { margin: 0; font: 800 40px/1.1 var(--amp-font); }
  .hsub { margin: 6px 0 0; color: var(--amp-text-muted); font-size: 14px; }
  .tabs { display: flex; gap: 22px; border-bottom: 1px solid var(--amp-line); overflow-x: auto; scrollbar-width: none; }
  .tabs button { padding: 10px 0; border: 0; border-bottom: 3px solid transparent; margin-bottom: -1px; background: none; color: var(--amp-text-soft); font: 600 15px var(--amp-font); cursor: pointer; white-space: nowrap; }
  .tabs button.on { color: var(--amp-accent); border-bottom-color: var(--amp-accent); }
  .count { margin-left: 4px; font-size: 12px; color: var(--amp-text-muted); }
  .hero { position: relative; overflow: hidden; display: flex; gap: 24px; align-items: center; padding: 22px; border-radius: 16px;
    background: linear-gradient(110deg, color-mix(in srgb, var(--tint) 45%, var(--amp-bg)) 0%, var(--amp-panel) 70%); }
  .waves { position: absolute; right: 0; top: 0; width: 45%; height: 100%; opacity: .25; }
  .waves path { fill: none; stroke: var(--amp-text); stroke-width: 1.2; }
  .hart-big { position: relative; width: 184px; height: 184px; flex: none; border-radius: 14px; object-fit: cover; box-shadow: var(--amp-shadow-art); font-size: 56px; }
  .ht { position: relative; min-width: 0; display: flex; flex-direction: column; gap: 6px; }
  .kicker { color: var(--amp-accent); font: 800 12px var(--amp-font); letter-spacing: 1.4px; text-transform: uppercase; }
  .htitle { font: 800 30px/1.15 var(--amp-font); margin: 0; }
  .hbar { display: flex; align-items: center; gap: 12px; margin-top: 6px; }
  .hbar .bar { width: min(420px, 50vw); margin: 0; height: 5px; }
  .hact { display: flex; align-items: center; gap: 12px; margin-top: 8px; }
  .where { font-size: 13px; color: var(--amp-text-muted); }
  .rowhead { display: flex; align-items: center; justify-content: space-between; gap: 10px; margin-bottom: 8px; }
  .rowhead h3 { margin: 0; font-size: 18px; color: var(--amp-text); }
  .pager { display: inline-flex; gap: 6px; }
  .pager button { width: 32px; height: 32px; border-radius: 50%; border: 1px solid var(--amp-border); background: none; color: var(--amp-text); cursor: pointer; font-size: 16px; }
  .pager button:disabled { opacity: .35; cursor: default; }
  .covers { list-style: none; margin: 0; padding: 0; display: grid; grid-template-columns: repeat(5, minmax(0, 1fr)); gap: 16px; }
  .cv { width: 100%; display: flex; flex-direction: column; gap: 6px; padding: 0; border: 0; background: none; color: var(--amp-text); text-align: left; cursor: pointer; font: inherit; }
  .cvart { position: relative; display: block; }
  .cvbadge { position: absolute; right: 8px; bottom: 8px; padding: 3px 8px; border-radius: var(--amp-radius-pill); background: color-mix(in srgb, var(--amp-bg-deep) 85%, transparent); font: 700 11px var(--amp-font); }
  .cvbadge.exp { background: color-mix(in srgb, var(--amp-warn) 16%, var(--amp-bg)); color: var(--amp-warn); }
  .cv .bar { margin: 0; height: 4px; max-width: none; }
  .cvt { font-size: 15px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .cv small { color: var(--amp-text-muted); font-size: 13px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .cols { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px; }
  .col { padding: 16px; }
  .pill.warn { background: color-mix(in srgb, var(--amp-warn) 16%, var(--amp-bg)); color: var(--amp-warn); }
  .link { background: none; border: 0; padding: 0; color: var(--amp-accent); font: 600 13px var(--amp-font); cursor: pointer; }
  @media (max-width: 1000px) { .covers { grid-template-columns: repeat(3, minmax(0, 1fr)); } .cols { grid-template-columns: minmax(0, 1fr); } }
  @media (max-width: 720px) { .hero { gap: 14px; padding: 14px; } .hart-big { width: 88px; height: 88px; } .htitle { font-size: 20px; } .covers { display: flex; overflow-x: auto; } .covers li { flex: 0 0 132px; width: 132px; min-width: 0; } }
  .panel { background: var(--amp-panel); border: 1px solid var(--amp-line); border-radius: var(--amp-radius-lg); }
  .continue { display: grid; grid-template-columns: repeat(auto-fit, minmax(300px, 1fr)); gap: 12px; }
  .cont { display: flex; align-items: center; gap: 14px; padding: 14px 16px; min-width: 0; }
  .big { width: 48px; height: 48px; flex: none; display: flex; align-items: center; justify-content: center; border: 0; border-radius: 50%; background: var(--amp-accent); color: var(--amp-on-accent); cursor: pointer; }
  .split { display: grid; grid-template-columns: minmax(220px, 320px) minmax(0, 1fr); gap: 16px; align-items: start; }
  @media (max-width: 860px) { .split { grid-template-columns: minmax(0, 1fr); } }
  .shows { display: flex; flex-direction: column; gap: 10px; min-width: 0; }
  .grid { list-style: none; margin: 0; padding: 0; display: grid; grid-template-columns: repeat(auto-fill, minmax(92px, 1fr)); gap: 12px 10px; }
  .tile { width: 100%; display: flex; flex-direction: column; gap: 6px; padding: 0; border: 0; background: none; color: var(--amp-text); text-align: left; cursor: pointer; font: 600 13px var(--amp-font); }
  .tart { position: relative; display: block; border-radius: var(--amp-radius-md); outline: 2px solid transparent; outline-offset: 2px; transition: outline-color var(--amp-dur-fast) var(--amp-ease-out); }
  .tile.cur .tart { outline-color: var(--amp-accent); }
  .tile:hover .tart { outline-color: var(--amp-border); }
  .tile.cur:hover .tart { outline-color: var(--amp-accent); }
  .tname { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .badge { position: absolute; top: 6px; right: 6px; padding: 2px 7px; border-radius: var(--amp-radius-pill); background: var(--amp-bg-deep); color: var(--amp-accent); font: 700 11px var(--amp-font); }
  .more { align-self: flex-start; }
  .search { display: flex; }
  .right { padding: 16px; display: flex; flex-direction: column; gap: 10px; min-width: 0; }
  .rhead { display: flex; align-items: center; gap: 14px; padding-bottom: 12px; border-bottom: 1px solid var(--amp-line); }
  h2 { margin: 0; font: 700 22px var(--amp-font-display); }
  h3 { margin: 6px 0 0; font-size: 14px; color: var(--amp-text-soft); }
  .desc { margin: 0; color: var(--amp-text-muted); font-size: 13px; display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
  .list { list-style: none; margin: 0; padding: 0; }
  .ep { display: flex; align-items: center; gap: 12px; padding: 10px 4px; border-top: 1px solid var(--amp-line); }
  .ep:first-child { border-top: 0; }
  .ep.now .title { color: var(--amp-accent); }
  .ep.done .title, .ep.done .sub { color: var(--amp-text-dim); }
  .play { width: 40px; height: 40px; flex: none; display: flex; align-items: center; justify-content: center; border: 0; border-radius: 50%; background: var(--amp-raised-low); color: var(--amp-text); cursor: pointer; }
  .play:hover { background: var(--amp-raised); }
  .t { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  .title { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .sub { font-size: 12px; color: var(--amp-text-muted); }
  .bar { margin-top: 6px; height: 3px; max-width: 560px; border-radius: 2px; background: var(--amp-raised); overflow: hidden; }
  .bar span { display: block; height: 100%; background: var(--amp-accent); }
  .pill { flex: none; padding: 3px 10px; border-radius: var(--amp-radius-pill); font: 700 12px var(--amp-font); }
  .pill.accent { background: color-mix(in srgb, var(--amp-accent) 16%, transparent); color: var(--amp-accent); }
  .pill.ok { background: color-mix(in srgb, var(--amp-ok) 16%, transparent); color: var(--amp-ok-soft); }
  .pill.info { background: color-mix(in srgb, var(--amp-info) 18%, transparent); color: var(--amp-info-soft); }
  .pill.muted { background: var(--amp-raised-low); color: var(--amp-text-dim); }
  .ph, .timg.ph { display: grid; place-items: center; background: linear-gradient(135deg, var(--amp-accent-violet), var(--amp-accent)); color: var(--amp-text); font: 800 22px var(--amp-font-display); }
  .timg { width: 100%; aspect-ratio: 1; display: block; border-radius: var(--amp-radius-md); object-fit: cover; }
  .cart { width: 64px; height: 64px; flex: none; border-radius: var(--amp-radius); object-fit: cover; }
  .hart { width: 56px; height: 56px; flex: none; border-radius: var(--amp-radius); object-fit: cover; }
  .mini { width: 40px; height: 40px; flex: none; border-radius: 8px; object-fit: cover; font-size: 16px; }
  .cards { list-style: none; margin: 0; padding: 0; display: grid; grid-template-columns: repeat(auto-fill, minmax(260px, 1fr)); gap: 10px; }
  .card { display: flex; align-items: center; gap: 12px; padding: 10px; border-radius: var(--amp-radius); background: var(--amp-raised-low); }
  .card img, .card .art { width: 52px; height: 52px; border-radius: 10px; object-fit: cover; flex: none; }
  .ct { flex: 1; min-width: 0; }
  .ct .title { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .check { display: flex; align-items: center; gap: 10px; font-size: 15px; font-weight: 600; }
  .calm { color: var(--amp-text-muted); padding: 4px; margin: 0; }
  .calm p { margin: 4px 0 0; }
  @media (max-width: 720px) { .pod { padding: 12px; } h1 { font-size: 26px; } }
</style>
