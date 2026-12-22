<script lang="ts">
  // The app shell: side menu, the current screen on the stage, and the player bar.
  // On phones the menu collapses behind the logo and drops down from the top.
  import Library from './screens/Library.svelte'
  import Playlists from './screens/Playlists.svelte'
  import Podcasts from './screens/Podcasts.svelte'
  import Settings from './screens/Settings.svelte'
  import Placeholder from './screens/Placeholder.svelte'
  import PlayerBar from './components/PlayerBar.svelte'
  import { Logo, Stage, focusStage } from '@amp/kit'

  type Route = 'music' | 'playlists' | 'podcasts' | 'dj' | 'cast' | 'remote' | 'lab' | 'downloader' | 'addons' | 'settings'
  interface Item { id: Route, name: string, title: string, waiting?: string }
  const main: Item[] = [
    { id: 'music', name: 'Music', title: 'LIBRARY' },
    { id: 'playlists', name: 'Playlists', title: 'PLAYLISTS' },
    { id: 'podcasts', name: 'Podcasts', title: 'PODCASTS' },
    { id: 'dj', name: 'DJ', title: 'DJ', waiting: 'The DJ arrives with the DJ engine (Phase H).' },
  ]
  const addons: Item[] = [
    { id: 'cast', name: 'Cast', title: 'CAST', waiting: 'Cast arrives as an add-on after the add-on manager is built.' },
    { id: 'remote', name: 'Remote', title: 'REMOTE', waiting: 'Remote arrives as an add-on after the add-on manager is built.' },
    { id: 'lab', name: 'Lab', title: 'LAB', waiting: 'Lab arrives as an add-on after the add-on manager is built.' },
    { id: 'downloader', name: 'Downloader', title: 'DOWNLOADER', waiting: 'Downloader arrives as an add-on after the add-on manager is built.' },
  ]
  const all: Item[] = [...main, ...addons,
    { id: 'addons', name: 'Manage add-ons', title: 'ADD-ONS', waiting: 'The add-on manager is being built next (issue #17).' },
    { id: 'settings', name: 'Settings', title: 'SETTINGS' }]

  const fromHash = (): Route => {
    const id = location.hash.replace(/^#\/?/, '') as Route
    return all.some(n => n.id === id) ? id : 'music'
  }
  let route: Route = $state(fromHash())
  let waiting: number | null = $state(null)
  let menuOpen = $state(false)
  const here = $derived(all.find(n => n.id === route)!)

  $effect(() => {
    if (!menuOpen) return
    const release = focusStage()
    document.querySelector<HTMLElement>('#main-nav a')?.focus()
    return release
  })
</script>

<svelte:window
  onhashchange={() => { route = fromHash(); menuOpen = false }}
  onkeydown={e => { if (e.key === 'Escape' && menuOpen) menuOpen = false }}
/>

{#snippet link(item: Item, small = false)}
  <a href="#/{item.id}" class:current={route === item.id} class:small aria-current={route === item.id ? 'page' : undefined}>
    <span>{item.name}</span>
    {#if item.id === 'music' && waiting}<span class="badge" title="Songs waiting for analysis">{waiting}</span>{/if}
  </a>
{/snippet}

<div class="app">
  <div class="shell">
    <header class="topbar">
      <button class="menu-button" aria-controls="main-nav" aria-expanded={menuOpen} aria-label="Menu" onclick={() => (menuOpen = !menuOpen)}>
        <Logo title={here.title} size={22} />
        <svg class="chevron" class:open={menuOpen} viewBox="0 0 24 24" aria-hidden="true"><path d="M6 9l6 6 6-6" /></svg>
      </button>
      <span class="here">{here.name}</span>
    </header>
    {#if menuOpen}<button class="scrim" aria-label="Close menu" tabindex="-1" onclick={() => (menuOpen = false)}></button>{/if}

    <nav id="main-nav" aria-label="AMP Verse" class:open={menuOpen}>
      <div class="brand"><Logo title={here.title} /></div>
      {#each main as item}{@render link(item)}{/each}
      <div class="amp-label group">Add-ons</div>
      {#each addons as item}{@render link(item)}{/each}
      {@render link(all.find(n => n.id === 'addons')!, true)}
      <span class="spacer"></span>
      {@render link(all.find(n => n.id === 'settings')!)}
    </nav>

    <Stage scene={route}>
      {#if route === 'music'}
        <Library onstats={s => (waiting = s.waiting || null)} />
      {:else if route === 'playlists'}
        <Playlists />
      {:else if route === 'podcasts'}
        <Podcasts />
      {:else if route === 'settings'}
        <Settings />
      {:else}
        <Placeholder title={here.name} message={here.waiting} />
      {/if}
    </Stage>
  </div>
  <PlayerBar />
</div>

<style>
  .app { min-height: 100vh; display: flex; flex-direction: column; background: var(--amp-bg); }
  .shell { flex: 1; display: flex; flex-wrap: wrap; align-items: stretch; }
  nav {
    flex: 0 0 220px; background: var(--amp-panel); padding: 20px 14px;
    display: flex; flex-direction: column; gap: 3px; position: sticky; top: 0; align-self: flex-start;
    min-height: calc(100vh - 74px); box-sizing: border-box;
  }
  .brand { padding: 0 10px 18px; }
  nav a {
    display: flex; justify-content: space-between; align-items: center; padding: 10px 12px;
    border-radius: var(--amp-radius); text-decoration: none; font-weight: 600; font-size: 15px; color: var(--amp-text-soft);
  }
  nav a:hover { color: var(--amp-text); background: var(--amp-raised-low); }
  nav a.current { background: var(--amp-selected); color: var(--amp-text); }
  nav a.small { padding: 8px 12px; font-size: 13px; color: var(--amp-text-muted); }
  .group { padding: 18px 12px 6px; }
  .spacer { flex: 1; min-height: 18px; }
  .badge { font-size: 12px; color: var(--amp-accent); }
  .shell > :global(.stage) { flex: 1 1 0; }
  .topbar, .scrim { display: none; }

  @media (max-width: 720px) {
    .shell { flex-direction: column; flex-wrap: nowrap; --amp-topbar-h: 54px; }
    .brand { display: none; }
    .topbar {
      display: flex; align-items: center; gap: 12px; position: sticky; top: 0; z-index: 31; height: var(--amp-topbar-h);
      box-sizing: border-box; padding: 10px 14px; background: var(--amp-panel); border-bottom: 1px solid var(--amp-line);
    }
    .menu-button { display: flex; align-items: center; gap: 6px; padding: 6px 8px; margin-left: -8px; border: 0; border-radius: 10px; background: none; color: inherit; cursor: pointer; }
    .chevron { width: 16px; height: 16px; fill: none; stroke: var(--amp-text-muted); stroke-width: 2.6; stroke-linecap: round; transition: transform var(--amp-dur) var(--amp-ease-in-out); }
    .chevron.open { transform: rotate(180deg); }
    .here { margin-left: auto; font-weight: 700; color: var(--amp-text-soft); }
    .scrim { display: block; position: fixed; inset: 0; z-index: 29; border: 0; background: var(--amp-scrim, #05070acc); animation: fade-in var(--amp-dur) var(--amp-ease-out); }
    nav {
      position: fixed; top: var(--amp-topbar-h); left: 0; right: 0; z-index: 30; min-height: 0;
      max-height: calc(85vh - var(--amp-topbar-h)); overflow-y: auto; padding: 14px 14px 18px;
      border-radius: 0 0 20px 20px; box-shadow: 0 24px 60px #000c;
      transform: translateY(calc(-100% - var(--amp-topbar-h))); visibility: hidden;
      transition: transform var(--amp-dur-slow) var(--amp-ease-in-out), visibility 0s linear var(--amp-dur-slow);
    }
    nav.open { transform: none; visibility: visible; transition: transform var(--amp-dur-slow) var(--amp-ease-out), visibility 0s; }
    .spacer { display: none; }
  }
  @keyframes fade-in { from { opacity: 0 } }
  @media (prefers-reduced-motion: reduce) { nav, nav.open, .chevron { transition: none; } .scrim { animation: none; } }
</style>
