<script lang="ts">
  import { rememberPlay } from './lib/shelf.svelte'
  import { profileNotice, roster } from './lib/profiles'
  import CastButton from './components/CastButton.svelte'
  let lastPlayed = ''
  $effect(() => {
    const song = player.now
    if (player.status === 'stopped') lastPlayed = ''
    if (player.status === 'playing' && song?.kind === 'song' && lastPlayed !== song.id) {
      const owner = $roster.rows?.find(p => p.me || p.this_device)?.id
      if (!owner && !$roster.missing && !$roster.rows) return
      lastPlayed = song.id
      rememberPlay(owner, song.id)
      const source=player.listSource
      if(source?.kind==='smart' && !source.owner && source.songs.has(song.id)){
        const key='amp.radio.history.'+(owner||'local')+'.'+source.id
        try{
          const old=JSON.parse(localStorage.getItem(key)||'[]')
          localStorage.setItem(key,JSON.stringify([{id:song.id,title:song.title},...old.slice(0,49)]))
        }catch{ /* History is optional on devices without storage. */ }
      }
    }
  })
  // The app shell: side menu, the current screen on the stage, and the player bar.
  // On phones the menu collapses behind the logo and drops down from the top.
  import Music from './screens/Music.svelte'
  import LibraryHub, { libraryTabs, tabs, type Tab } from './screens/LibraryHub.svelte'
  import Podcasts from './screens/Podcasts.svelte'
  import Bookshelf from './screens/Bookshelf.svelte'
  import Dj from './screens/Dj.svelte'
  import MeBadge from './components/MeBadge.svelte'
  import { player } from './lib/player.svelte'
  import { dj } from './lib/dj.svelte'
  import Addons, { managerTabs } from './screens/Addons.svelte'
  import Cast from './screens/Cast.svelte'
  import Alerts from './components/icq/Alerts.svelte'
  import { unread } from './components/icq/unread.svelte'
  import Icq from './screens/Icq.svelte'
  import Remote from './screens/Remote.svelte'
  import Downloader from './screens/Downloader.svelte'
  import { sharedAudioLink } from './lib/downloader-link'
  import { inApp } from '@amp/api'
  import { call } from './lib/engine'
  import Lab from './screens/Lab.svelte'
  import Placeholder from './screens/Placeholder.svelte'
  import PlayerHandle from './components/PlayerHandle.svelte'
  import PlayerBar from './components/PlayerBar.svelte'
  import { onMount } from 'svelte'
  import { watchMissing } from './lib/hits'
  import { Logo, Stage, focusStage, Icon, GeniusWorking, type IconName } from '@amp/kit'
  import { geniusBusy } from './lib/genius-busy.svelte'
  import { startDesktopPlayer } from './lib/desktop-player.svelte'
  import { playbackSessions } from './lib/playbackSessions.svelte'
  import { installed, hasScreen, addonHref } from './lib/modules.svelte'
  import { skin } from './lib/skin.svelte'
  import { scans } from './lib/scans.svelte'
  import { Dialog as MixDialog } from '@amp/kit'
  import StationDialog from './components/StationDialog.svelte'
  import EditSong from './components/EditSong.svelte'
  import OpenedFile from './components/OpenedFile.svelte'
  import FirstRun from './components/FirstRun.svelte'
  import ConnectionCover from './components/ConnectionCover.svelte'
  import { taskbarIcon } from './lib/taskbar.svelte'

  // The menu lists modules: Player and Library always, then Cast, Remote and DJ if this edition has
  // them, then add-ons the user installed. Nothing that isn't installed shows up.
  type Route = 'music' | 'library' | 'dj' | 'cast' | 'remote' | 'icq' | 'podcasts' | 'bookshelf' | 'lab' | 'downloader' | 'addons' | 'settings' | 'addon'
  interface Item { id: Route, name: string, title: string, icon?: IconName, waiting?: string, href?: string, key?: string }
  const catalog: Record<Route, Item> = {
    music: { id: 'music', name: 'Music', title: 'PLAYER', icon: 'music' },
    library: { id: 'library', name: 'Library', title: 'LIBRARY', icon: 'library' },
    dj: { id: 'dj', name: 'DJ', title: 'DJ', icon: 'dj' },
    cast: { id: 'cast', name: 'Cast', title: 'CAST', icon: 'mic' },
    icq: { id: 'icq', name: 'ICQ', title: 'ICQ', icon: 'icq' },
    remote: { id: 'remote', name: 'Remote', title: 'REMOTE', icon: 'remote' },
    podcasts: { id: 'podcasts', name: 'Podcasts', title: 'PODCASTS', icon: 'podcast' },
    bookshelf: { id: 'bookshelf', name: 'Bookshelf', title: 'BOOKSHELF', icon: 'book' },
    lab: { id: 'lab', name: 'Lab', title: 'LAB', icon: 'lab' },
    downloader: { id: 'downloader', name: 'Downloader', title: 'DOWNLOADER', icon: 'download' },
    addons: { id: 'addons', name: 'Manager', title: 'MANAGER', icon: 'settings' },
    settings: { id: 'settings', name: 'Settings', title: 'SETTINGS', icon: 'settings' },
    addon: { id: 'addon', name: 'Add-on', title: 'ADD-ON', icon: 'puzzle' },
  }
  onMount(() => { installed.start(); skin.start(); scans.start(); taskbarIcon.start(); geniusBusy.start(); void startDesktopPlayer() })
  onMount(() => playbackSessions.start())
  onMount(watchMissing)
  onMount(() => {
    const reconnect = () => {
      if (inApp() && installed.engines.has('server')) void call('server', 'renew_access').catch(() => {})
    }
    window.addEventListener('online', reconnect)
    return () => window.removeEventListener('online', reconnect)
  })
  const main = $derived([catalog.music, catalog.library, ...installed.modules.map(m => catalog[m])])
  // Third-party add-ons get #/addon/<id> until they bring a screen of their own (web screens, #17).
  const others: Item[] = $derived(installed.others.map(m => ({
    id: 'addon', key: m.id, href: addonHref(m.id), name: m.name, title: m.title.length > 12 ? 'ADD-ON' : m.title,
    waiting: `${m.name} is installed and running. It doesn't have a screen in this version of AMP Verse yet.`,
  })))
  import { MediaQuery } from 'svelte/reactivity'
  const phone = new MediaQuery('(max-width: 720px)')
  const canChat = $derived(installed.engines.has('server') &&
    installed.engines.has('icq'))
  const addons = $derived([...installed.addons.filter(a => a !== 'lab' || installed.editorVisible).map(a => a === 'downloader' && installed.edition === 'server' ? {...catalog[a],name:'Providers & hitlist',title:'PROVIDERS'} : catalog[a]), ...(canChat ? [catalog.icq] : []), ...others])
  const all = Object.values(catalog)

  // #/library/playlists → Library on its Playlists tab. Old #/playlists and #/podcasts links still work.
  function parse(): { route: Route, tab: Tab, addon: string } {
    const [first, second] = location.hash.replace(/^#\/?/, '').split('/')
    let addon = ''
    if (first === 'addon' && second) {
      try { addon = decodeURIComponent(second) } catch { addon = second }
      if (hasScreen(addon)) return { route: addon, tab: 'songs', addon: '' }
    }
    if (first === 'playlists') return { route: 'library', tab: first, addon: '' }
    const route = (all.some(n => n.id === first) ? first : 'music') as Route
    const tab = (tabs.some(t => t.id === second) || (first === 'music' && second === 'queue') ? second : route === 'library' && !second ? 'for-you' : 'songs') as Tab
    return { route, tab, addon }
  }
  function readManagerTab() {
    const id = location.hash.replace(/^#\/?/, '').split('/')[1]
    return managerTabs.find(t => t.id === id)?.id ?? 'installed'
  }
  let managerTab = $state(readManagerTab())
  let expanded = $state<Route>()
  let route: Route = $state(parse().route)
  const hasBar = $derived(route !== 'music' && route !== 'dj')
  const mobileChat = $derived(phone.current && route === 'icq' && canChat)
  let barHeight = $state(0)
  let barVisible = $state(true)
  let chatHeight = $state<number>()
  let chatTop = $state(0)
  $effect(() => {
    if (!mobileChat) return
    // Chrome shrinks the visual viewport. Some Android hosts resize the entire
    // window, so retain the unfocused height until the keyboard goes away.
    const viewport = window.visualViewport
    const keyboard = (navigator as Navigator & {
      virtualKeyboard?: EventTarget & { boundingRect: DOMRectReadOnly }
    }).virtualKeyboard
    let fullHeight = window.innerHeight
    let width = window.innerWidth
    let release: ReturnType<typeof setTimeout> | undefined
    const editor = '.icq input:not([type=file]), .icq textarea, .icq [contenteditable=true]'
    function resizeChat() {
      const typing = document.activeElement?.matches(editor)
      if (width !== window.innerWidth || (!typing && !release)) {
        width = window.innerWidth
        fullHeight = window.innerHeight
      }
      const top = Math.max(0, viewport?.offsetTop ?? 0)
      const rect = keyboard?.boundingRect
      // Android can overlay SwiftKey without resizing either viewport.
      // Measure against the original window so a resized WebView isn't charged twice.
      const ime = parseFloat(document.documentElement.style.getPropertyValue('--amp-host-keyboard')) || 0
      const limit = Math.max(fullHeight, window.innerHeight) - ime - top
      const height = Math.min(viewport?.height ?? window.innerHeight,
        ime && limit > 0 ? limit : window.innerHeight,
        rect?.height ? rect.top - top : window.innerHeight)
      const reduced = Math.max(fullHeight, window.innerHeight) - height > 100
      chatHeight = (typing || release) && height > 0 && (reduced || height < 500) ? Math.floor(height) : undefined
      chatTop = Math.floor(top)
    }
    function focusChanged(event: FocusEvent) {
      if (!(event.target instanceof Element && event.target.matches(editor))) return
      clearTimeout(release)
      // A tap on Send blurs the field before the click. Keep the button in place.
      release = event.type === 'focusout'
        ? setTimeout(() => { release = undefined; resizeChat() }, 300)
        : undefined
      resizeChat()
    }
    const insets = new MutationObserver(resizeChat)
    insets.observe(document.documentElement, { attributes: true, attributeFilter: ['style'] })
    resizeChat()
    viewport?.addEventListener('resize', resizeChat)
    viewport?.addEventListener('scroll', resizeChat)
    keyboard?.addEventListener('geometrychange', resizeChat)
    window.addEventListener('resize', resizeChat)
    document.addEventListener('focusin', focusChanged)
    document.addEventListener('focusout', focusChanged)
    return () => {
      clearTimeout(release)
      insets.disconnect()
      viewport?.removeEventListener('resize', resizeChat)
      viewport?.removeEventListener('scroll', resizeChat)
      keyboard?.removeEventListener('geometrychange', resizeChat)
      window.removeEventListener('resize', resizeChat)
      document.removeEventListener('focusin', focusChanged)
      document.removeEventListener('focusout', focusChanged)
      chatHeight = undefined
    }
  })
  let icqPlayerOpen = $state(false)
  const barOpen = $derived(mobileChat ? icqPlayerOpen : barVisible)
  function toggleBar() {
    if (mobileChat) icqPlayerOpen = !icqPlayerOpen
    else barVisible = !barVisible
  }
  $effect(() => { if (route !== 'icq') icqPlayerOpen = false })
  let tab: Tab = $state(parse().tab)
  let addon = $state(parse().addon)
  let waiting: number | null = $state(null)
  let menuOpen = $state(false)
  let sharedLink = $state<string | null>(null)
  onMount(() => {
    if (!inApp() || !/Android/i.test(navigator.userAgent)) return
    const host = window as Window & { __AMP_DOWNLOADER_LINK__?: string }
    function receive(event?: Event) {
      const link = sharedAudioLink((event as CustomEvent | undefined)?.detail ?? host.__AMP_DOWNLOADER_LINK__)
      delete host.__AMP_DOWNLOADER_LINK__
      if (!link) return
      sharedLink = link
      menuOpen = false
      location.hash = '#/downloader'
    }
    window.addEventListener('amp-downloader-link', receive)
    receive()
    return () => window.removeEventListener('amp-downloader-link', receive)
  })
  // Desktop: the menu folds to a slim strip. Issue 360 mockups: DJ Simple has the full menu and
  // DJ Pro the icon strip; each choice is remembered (DJ separately for Simple and Pro).
  const foldKey = (r: Route) => `amp.nav.folded.${r === 'dj' ? `dj.${dj.prefs.view}` : 'other'}`
  function readFold(r: Route): boolean {
    const dflt = r === 'dj' && dj.prefs.view === 'pro'
    try { const v = localStorage.getItem(foldKey(r)); return v == null ? dflt : v === '1' } catch { return dflt }
  }
  let folded = $state(readFold(parse().route))
  $effect(() => { void dj.prefs.view; folded = readFold(route) })
  function toggleFold() {
    folded = !folded
    try { localStorage.setItem(foldKey(route), folded ? '1' : '0') } catch { /* private mode */ }
  }
  const here = $derived(route === 'addon'
    ? others.find(o => o.key === addon) ?? { ...catalog.addon, waiting: 'That add-on isn\'t installed.' }
    : catalog[route])
  const current = (item: Item) => (route === item.id || (item.id === 'addons' && route === 'settings')) && (item.id !== 'addon' || addon === item.key)

  $effect(() => {
    if (!menuOpen) return
    if (!phone.current && route !== 'library') { menuOpen = false; return }
    const release = focusStage()
    document.querySelector<HTMLElement>('#main-nav a')?.focus()
    return () => {
      release()
      document.querySelector<HTMLButtonElement>('.menu-button')?.focus({ preventScroll: true })
    }
  })
</script>

{#snippet parent(item: Item, pages: readonly { id: string, name: string }[], selected: string)}
  {@const open = expanded === item.id}
  <div class="parent">
    {@render link(item)}
    <button class="branch" aria-expanded={open} aria-controls={item.id + '-sections'}
      aria-label={item.name + ' sections'} onclick={() => expanded = open ? undefined : item.id}>
      <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 9l6 6 6-6" /></svg>
    </button>
  </div>
  <div class="children" id={item.id + '-sections'} hidden={!open}>
    {#each pages as page}
      {@const active = current(item) && selected === page.id}
      <a href={'#/' + item.id + '/' + page.id} aria-current={active ? 'page' : undefined}
        class:current={active} onclick={() => menuOpen = false}>{page.name}</a>
    {/each}
  </div>
{/snippet}

{#if $profileNotice}
  <div class="profile-notice" role="status">
    {$profileNotice}
    <button class="amp-btn small" aria-label="Dismiss profile update" onclick={() => profileNotice.set('')}>×</button>
  </div>
{/if}

<svelte:window
  onhashchange={() => { const p = parse(); route = p.route; tab = p.tab; addon = p.addon; managerTab = readManagerTab(); menuOpen = false }}
  onkeydown={e => { if (e.key === 'Escape' && menuOpen) menuOpen = false }}
/>

{#snippet link(item: Item, small = false, poll = true)}
  {@const working = item.id === 'library' && geniusBusy.busy}
  <a data-part="nav-link" onclick={() => menuOpen = false} href={item.href ?? `#/${item.id}`} class:current={current(item)} class:small aria-current={current(item) && (expanded !== item.id || (folded && !phone.current)) ? 'page' : undefined}
    aria-label={working ? 'Library, Genius is working' : undefined} title={folded ? item.name : undefined}>
    <span class="ico">{#if working}<GeniusWorking size={22} />{:else}<Icon name={item.icon ?? 'puzzle'} size={22} stroke={1.8} />{/if}</span>
    <span class="name">{item.name}</span>
    {#if item.id === 'icq'}<Alerts {poll} />{/if}
    {#if working}<span class="genius-tag" aria-hidden="true">GENIUS…</span>
    {:else if item.id === 'library' && waiting}<span class="badge" title="Songs waiting for analysis">{waiting}</span>{/if}
  </a>
{/snippet}


<div class:typing={!!chatHeight} style:top={chatHeight ? chatTop + "px" : undefined} style:height={chatHeight ? chatHeight + "px" : undefined} class:barOpen style:--amp-phone-bar={hasBar && barOpen ? barHeight + "px" : "var(--amp-safe-bottom, 0px)"} class={['app', { messenger: route === 'icq' && canChat, 'no-bar': !hasBar || (!barOpen && !mobileChat) }]} data-part="app">
  {#if route==='library' && !phone.current}
    <div class="library-top">
      <button class="menu-button" aria-label="All sections" aria-expanded={menuOpen} onclick={()=>menuOpen=!menuOpen}><Logo size={22}/> ▾</button>
      {#each [catalog.music,catalog.library,...main.filter(i=>i.id==='dj'||i.id==='cast'),...(canChat?[catalog.icq]:[])] as item}
        {@render link(item.id==='music'?{...item,name:'Player'}:item, false, false)}
      {/each}
      <span class="spacer"></span><a href="#/library/songs" aria-label="Search songs"><Icon name="search" size={20}/></a>
      <a href={canChat?'#/icq/accounts':'#/settings'} aria-label="My profile"><Icon name="settings" size={20}/><MeBadge size={32}/></a>
    </div>
  {/if}
  <div class="shell" class:inLibrary={route==='library'}
    style:--amp-phone-bar={route === 'library' && phone.current ? `calc(56px + var(--amp-safe-bottom, 0px) + ${barOpen ? barHeight : 0}px)` : undefined}>
    <header class="topbar" data-part="topbar">
      <button class="menu-button" aria-controls="main-nav" aria-expanded={menuOpen} aria-label="Menu" onclick={() => (menuOpen = !menuOpen)}>
        <Logo size={22} />
        <svg class="chevron" class:open={menuOpen} viewBox="0 0 24 24" aria-hidden="true"><path d="M6 9l6 6 6-6" /></svg>
      </button>
      <span class="here"><MeBadge size={34} /></span>
      <CastButton />
    </header>
    {#if menuOpen}<button class="scrim" aria-label="Close menu" tabindex="-1" onclick={() => (menuOpen = false)}></button>{/if}

    {#if folded}
      <div class="rail" data-part="nav-rail">
        <button class="unfold" aria-controls="main-nav" aria-expanded="false" aria-label="Show menu" title="Show menu" onclick={toggleFold}>
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 6h16M4 12h16M4 18h16" /></svg>
        </button>
        {#each [...main, ...addons] as item (item.key ?? item.id)}{@render link(item, false, false)}{/each}
        <span class="spacer"></span>
        {@render link(catalog.addons)}
      </div>
    {/if}
    <nav id="main-nav" data-part="nav" aria-label="AMP Verse" class:open={menuOpen} class:folded>
      <div class="brand" data-part="logo"><Logo />
        <button class="fold" aria-controls="main-nav" aria-expanded="true" aria-label="Hide menu" title="Hide menu" onclick={toggleFold}>
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M15 6l-6 6 6 6" /></svg>
        </button>
      </div>
      {#each main as item}
        {#if item.id === 'library'}{@render parent(item, libraryTabs(), tab)}
        {:else}{@render link(item)}{/if}
      {/each}
      {#if addons.length}<div class="amp-label group">Add-ons</div>{/if}
      {#each addons as item (item.key ?? item.id)}{@render link(item)}{/each}
      <span class="spacer"></span>
      <span class="navline"></span>
      {@render parent(catalog.addons, managerTabs, route === 'settings' ? 'settings' : managerTab)}
    </nav>

    <div class="main">
    <!-- Desktop: a slim strip so the Cast icon sits top right without covering a screen's own buttons. -->
    {#if installed.has('cast')}
      <div class="corner">
        <CastButton />
      </div>
    {/if}
    <Stage scene={route === 'addon' ? `addon:${addon}` : route}>
      {#if route === 'music'}
        <Music {tab} onstats={s => (waiting = s.waiting || null)} />
      {:else if route === 'library'}
        <LibraryHub {tab} onstats={s => (waiting = s.waiting || null)} />
      {:else if route === 'podcasts'}
        <Podcasts />
      {:else if route === 'bookshelf'}
        <Bookshelf />
      {:else if route === 'addons'}
        <Addons tab={managerTab} />
      {:else if route === 'lab'}
        {#if installed.editorVisible}<Lab />{:else if installed.loaded}<Placeholder title="Lab" message="Processing is available. Enable the editor in Manager → Add-ons." />{/if}
      {:else if route === 'downloader'}
        <Downloader bind:sharedLink />
      {:else if route === 'icq'}
        {#if canChat}<Icq />{:else if installed.loaded}<Placeholder title="ICQ" message="Connect to an AMP server to chat." />{/if}
      {:else if route === 'remote'}
        <Remote />
      {:else if route === 'cast'}
        <Cast />
      {:else if route === 'dj'}
        <Dj />
      {:else if route === 'settings'}
        <Addons tab="settings" />
      {:else}
        <Placeholder title={here.name} message={here.waiting} />
      {/if}
    </Stage>
    </div>
  </div>
  {#if hasBar}
    <PlayerBar bind:barHeight />
    {#if !chatHeight}
      <PlayerHandle open={barOpen} playing={player.status === 'playing'} height={barHeight} chat={mobileChat} toggle={toggleBar} />
    {/if}
  {/if}
{#if route==='library' && phone.current}
  <div class="library-bottom">
    {#each [catalog.music,catalog.library,...main.filter(i=>i.id==='dj')] as item}
      <a href={'#/'+item.id} class:current={item.id==='library'}><Icon name={item.icon??'puzzle'} size={20}/>{item.id==='music'?'Home':item.name}</a>
    {/each}
    <a href={canChat?'#/icq/accounts':'#/settings'}><Icon name={catalog.settings.icon??'puzzle'} size={20}/>Me</a>
  </div>
{/if}
<OpenedFile />
<EditSong />
<StationDialog />
{#if player.loadingList || player.buffering}
  <div class="loading-list" role="status">{player.loadingList ? 'Loading playlist and buffering audio…' : 'Buffering music…'} <progress aria-label="Buffering audio"></progress></div>
{/if}
<MixDialog open={dj.warming || !!dj.retryWarmup} title={dj.retryWarmup ? 'DJ AI timed out' : 'DJ warming up…'} onclose={() => { dj.retryWarmup = null }}>
  {#if dj.retryWarmup}
    <p>The mix took too long to load. Retry with the same playlist and vibe.</p>
    <button class="amp-btn primary" onclick={dj.retryWarmup}>Retry</button>
  {:else}
    <progress aria-label="Loading the first track"></progress>
  {/if}
</MixDialog>
<FirstRun />
<ConnectionCover />
</div>

<style>
  .library-top,.library-bottom{display:flex;align-items:center;gap:8px;background:var(--amp-panel);border-bottom:1px solid var(--amp-line);padding:8px 18px}
  .library-top :global(a),.library-bottom a{display:flex;align-items:center;gap:7px;padding:9px 14px;color:var(--amp-text);font-weight:650;text-decoration:none;border-radius:30px}
  .library-top :global(a.current){background:var(--amp-accent);color:var(--amp-on-accent)}
  .library-top .menu-button{border:0;background:none;color:inherit;cursor:pointer;display:flex;align-items:center;gap:6px;margin-right:3vw}
  .library-top .spacer{flex:1}
  .library-bottom{position:sticky;bottom:0;z-index:16;justify-content:space-around;padding:0 0 var(--amp-safe-bottom);height:56px;box-sizing:content-box}
  .library-bottom a{flex-direction:column;gap:3px;font-size:12px}
  .library-bottom .current{color:var(--amp-accent)}
  @media(min-width:721px){
    .inLibrary .rail,.inLibrary nav:not(.open){display:none}
    .inLibrary nav.open{display:flex;position:fixed;top:64px;bottom:0;left:0;z-index:60;overflow:auto}
    .inLibrary .scrim{display:block;position:fixed;inset:0;background:var(--amp-scrim);z-index:59;border:none}
    .inLibrary .corner{display:none}
    .library-top{overflow-x:auto}
  }
  @media(max-width:720px){
    .app:has(.library-bottom) :global(.bar[data-part="player-bar"]){bottom:calc(56px + var(--amp-safe-bottom));min-height:62px;padding:6px 10px;grid-template-columns:minmax(0,1fr) auto;gap:6px}
    .app:has(.library-bottom) :global(.travel.open){bottom:calc(100px + var(--bar) + var(--amp-safe-bottom))}
    .app:has(.library-bottom) :global(.travel:not(.open)){bottom:calc(112px + var(--amp-safe-bottom))}
    .app:has(.library-bottom) :global(.bar .right){display:none}
    .app:has(.library-bottom) :global(.bar .middle){grid-area:1/2}
    .app:has(.library-bottom) :global(.bar .now){gap:6px}
    .app:has(.library-bottom) :global(.bar .art-slot > *){width:40px;height:40px}
    .app:has(.library-bottom) :global(.transport button[aria-label="Next"]){display:grid}
    .app:has(.library-bottom) :global(.bar .transport button.main){width:42px;height:42px}
  }

  .profile-notice { position: fixed; top: calc(12px + env(safe-area-inset-top)); right: 12px; max-width: min(380px, 90vw); padding: 10px; z-index: 9999; background: var(--amp-bg); border: 1px solid var(--amp-border); border-radius: 10px; }
  .app.messenger { height: 100dvh; min-height: 0; box-sizing: border-box; }
  .messenger .shell { min-height: 0; flex-wrap: nowrap; }
  .messenger .main, .messenger .main > :global(.stage) { min-height: 0; flex: 1 1 0; }
  .messenger :global(.stage) { grid-template-rows: minmax(0, 1fr); }
  .messenger :global(.scene) { min-height: 0; }
  @media (min-width: 721px) {
    .messenger nav, .messenger .rail { min-height: 0; align-self: stretch; overflow-y: auto; }
  }
  @media (max-width: 720px) {
    .app.messenger.typing { position:fixed; left:0; right:0; padding:var(--amp-safe-top) 0 0; }
    .messenger.typing :global(.scene) { flex-wrap:nowrap; }
    .messenger.typing :global(.icq .chat-strip) { display:none; }
    .messenger.typing .topbar, .messenger.typing > :global([data-part="player-bar"]),
    .messenger.typing :global(.icq > nav), .messenger.typing :global(.icq > header) { display:none; }
    .messenger.typing :global(.icq .panes) { min-height:0; }
    .app.messenger { padding-bottom: calc(60px + var(--amp-safe-bottom)); }
    .messenger > :global([data-part="player-bar"]) { --amp-safe-bottom: 0px; position: relative; flex: none; }
    .messenger > :global([data-part="player-bar"] .right) { display:none }
    .messenger .topbar { flex: none; gap: 4px; }
  }
  .app:not(.barOpen) > :global([data-part="player-bar"]) { display: none; }
  .loading-list { position: fixed; z-index: 100; top: 50%; left: 50%; transform: translate(-50%, -50%); width: min(80vw, 320px); padding: 20px; background: var(--amp-raised); color: var(--amp-text); border-radius: var(--amp-radius-lg); box-shadow: var(--amp-shadow-menu); }
  .loading-list progress { display: block; width: 100%; margin-top: 12px; accent-color: var(--amp-accent); }
  /* Without the player bar (the Music screen), the page itself keeps clear of the phone's navigation bar. */
  .app.no-bar { padding-bottom: var(--amp-safe-bottom); box-sizing: border-box; }
  /* Room for the phone's status bar: the app draws edge to edge on Android (see lib/safe-area.ts). */
  .app { --amp-safe-top: max(env(safe-area-inset-top, 0px), var(--amp-host-safe-top, 0px)); --amp-safe-bottom: var(--amp-user-safe-bottom, max(env(safe-area-inset-bottom, 0px), var(--amp-host-safe-bottom, 0px))); min-height: 100vh; display: flex; flex-direction: column; background: var(--amp-bg); }
  .shell { flex: 1; display: flex; flex-wrap: wrap; align-items: stretch; }
  nav > *, .rail > * { flex-shrink: 0; }
  .parent { display: flex; gap: 2px; }
  nav .parent a { flex: 1; min-width: 0; gap: 8px; }
  .branch { display: grid; place-items: center; width: 42px; min-height: 44px; flex: none; border-radius: var(--amp-radius); border: 0; color: var(--amp-text-muted); background: none; cursor: pointer; }
  .branch:hover, .branch[aria-expanded="true"] { background: var(--amp-raised-low); color: var(--amp-text); }
  .branch svg { width: 18px; height: 18px; fill: none; stroke: currentColor; stroke-width: 2; }
  .branch[aria-expanded="true"] svg { transform: rotate(180deg); }
  .children { margin: 0 0 4px 22px; padding-left: 8px; border-left: 1px solid var(--amp-line); }
  nav .children a { font-size: 14px; font-weight: 500; color: var(--amp-text-muted); }
  @media (min-width: 721px) {
    nav, .rail { min-height: calc(100dvh - 74px); max-height: calc(100dvh - 74px); overflow-y: auto; }
    .no-bar nav, .no-bar .rail { max-height: 100dvh; }
    .parent .genius-tag { display: none; }
  }
  .navline { height: 1px; background: var(--amp-line); margin: 8px 6px; }
  nav {
    flex: 0 0 220px; background: var(--amp-panel); padding: calc(20px + var(--amp-safe-top)) 14px 20px;
    display: flex; flex-direction: column; gap: 3px; position: sticky; top: 0; align-self: flex-start;
    min-height: calc(100vh - 74px); box-sizing: border-box;
  }
  .brand { padding: 0 4px 18px 10px; display: flex; align-items: center; gap: 6px; }
  .fold { margin-left: auto; }
  .fold, .unfold { flex: none; display: grid; place-items: center; width: 30px; height: 30px; padding: 0; border: 0; border-radius: 8px; background: transparent; color: var(--amp-text-muted); cursor: pointer; }
  .fold:hover, .unfold:hover { background: var(--amp-raised-low); color: var(--amp-text); }
  .fold svg, .unfold svg { width: 18px; height: 18px; fill: none; stroke: currentColor; stroke-width: 2.4; stroke-linecap: round; stroke-linejoin: round; }
  nav.folded { display: none; }
  .rail { flex: 0 0 64px; display: flex; flex-direction: column; align-items: center; gap: 4px; padding-top: calc(14px + var(--amp-safe-top)); background: var(--amp-panel); position: sticky; top: 0; align-self: flex-start; min-height: calc(100vh - 74px); box-sizing: border-box; }
  .no-bar .rail { min-height: 100vh; }
  nav a, .rail a {
    position: relative; display: flex; align-items: center; gap: 12px; padding: 10px 12px;
    border-radius: var(--amp-radius); text-decoration: none; font-weight: 600; font-size: 15px; color: var(--amp-text);
  }
  .ico { display: grid; place-items: center; flex: none; width: 22px; height: 22px; }
  .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  nav a:hover, .rail a:hover { background: var(--amp-raised-low); }
  nav a.current, .rail a.current { background: color-mix(in srgb, var(--amp-accent) 14%, transparent); color: var(--amp-accent); }
  nav a.small { padding: 8px 12px; font-size: 13px; color: var(--amp-text-muted); }
  .rail a { padding: 10px; }
  .rail a .name, .rail a .badge, .rail a .genius-tag { display: none; }
  .genius-tag { font: 400 10px/1 ui-monospace, 'Share Tech Mono', Consolas, monospace; letter-spacing: .5px; color: var(--amp-accent); }
  .group { padding: 18px 12px 6px; border-top: 1px solid var(--amp-line); margin-top: 12px; }
  .spacer { flex: 1; min-height: 18px; }
  .badge { font-size: 12px; color: var(--amp-accent); }
  .shell > :global(.stage) { flex: 1 1 0; }
  .no-bar nav { min-height: 100dvh; }
  .topbar, .scrim { display: none; }
  /* Cast, top right on desktop (the phone has it in the top bar). */
  .main { flex: 1 1 600px; min-width: 0; display: flex; flex-direction: column; }
  .main > :global(.stage) { flex: 1 1 auto; }
  .corner { display: flex; align-items: center; gap: 4px; justify-content: flex-end; padding: 6px 14px 0; height: 38px; box-sizing: content-box; }

  @media (max-width: 720px) {
    .corner { display: none; }
    .shell { flex-direction: column; flex-wrap: nowrap; --amp-topbar-h: 54px; }
    .brand { display: none; }
    .rail { display: none; }
    nav.folded { display: flex; }
    nav a, .branch { min-height: 48px; box-sizing: border-box; }
    .branch { width: 48px; }
    .rail a { display: none; }
    .topbar {
      display: flex; align-items: center; gap: 4px; position: sticky; top: 0; z-index: 31; height: calc(var(--amp-topbar-h) + var(--amp-safe-top));
      box-sizing: border-box; padding: calc(10px + var(--amp-safe-top)) 14px 10px; background: var(--amp-panel); border-bottom: 1px solid var(--amp-line);
    }
    .menu-button { display: flex; align-items: center; gap: 6px; padding: 6px 8px; margin-left: -8px; border: 0; border-radius: 10px; background: none; color: inherit; cursor: pointer; }
    .chevron { width: 16px; height: 16px; fill: none; stroke: var(--amp-text-muted); stroke-width: 2.6; stroke-linecap: round; transition: transform var(--amp-dur) var(--amp-ease-in-out); }
    .chevron.open { transform: rotate(180deg); }
    .here { margin-left: auto; font-weight: 700; color: var(--amp-text-soft); }
    .scrim { display: block; position: fixed; inset: 0; z-index: 29; border: 0; background: var(--amp-scrim); animation: fade-in var(--amp-dur) var(--amp-ease-out); backdrop-filter: blur(var(--amp-focus-blur)) brightness(.75); -webkit-backdrop-filter: blur(var(--amp-focus-blur)) brightness(.75); }
    .no-bar nav { min-height: 0; }
    nav {
      position: fixed; top: calc(var(--amp-topbar-h) + var(--amp-safe-top)); left: 0; right: 0; z-index: 30; min-height: 0;
      max-height: calc(85vh - var(--amp-topbar-h) - var(--amp-safe-top)); overflow-y: auto; padding: 14px 14px 18px;
      border-radius: 0 0 20px 20px; box-shadow: var(--amp-shadow-menu);
      transform: translateY(calc(-100% - var(--amp-topbar-h) - var(--amp-safe-top))); visibility: hidden;
      transition: transform var(--amp-dur-slow) var(--amp-ease-in-out), visibility 0s linear var(--amp-dur-slow);
    }
    nav.open { transform: none; visibility: visible; transition: transform var(--amp-dur-slow) var(--amp-ease-out), visibility 0s; }
    .spacer { display: none; }
  }
  @keyframes fade-in { from { opacity: 0 } }
  @media (prefers-reduced-motion: reduce) { nav, nav.open, .chevron { transition: none; } .scrim { animation: none; } }
</style>
