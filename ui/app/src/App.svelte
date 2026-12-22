<script lang="ts">
  // Desktop and web shell: left nav, then the current screen.
  // On phones the nav collapses behind the logo and drops down from the top.
  import Library from './screens/Library.svelte'
  import Placeholder from './screens/Placeholder.svelte'
  import { Logo, Stage, focusStage } from '@amp/kit'

  type Route = 'music' | 'playlists' | 'devices' | 'analyze'
  const nav: { id: Route, name: string }[] = [
    { id: 'music', name: 'Music' },
    { id: 'playlists', name: 'Playlists' },
    { id: 'devices', name: 'Devices' },
    { id: 'analyze', name: 'Analyze' },
  ]
  const tools = ['Sources', 'Tags & artwork', 'Organise & duplicates', 'History', 'Transcribe', 'Equalizer', 'Library data & rollback']

  const fromHash = (): Route => {
    const id = location.hash.replace(/^#\/?/, '') as Route
    return nav.some(n => n.id === id) ? id : 'music'
  }
  let route: Route = $state(fromHash())
  let waiting: number | null = $state(null)
  let menuOpen = $state(false)

  // While the phone menu is open the screen behind it steps back (stage focus).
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

<div class="shell">
  <header class="topbar">
    <button class="menu-button" aria-controls="main-nav" aria-expanded={menuOpen} aria-label="Menu" onclick={() => (menuOpen = !menuOpen)}>
      <Logo title="LIBRARY" size={22} />
      <svg class="chevron" class:open={menuOpen} viewBox="0 0 24 24" aria-hidden="true"><path d="M6 9l6 6 6-6" /></svg>
    </button>
    <span class="here">{nav.find(n => n.id === route)!.name}</span>
  </header>
  {#if menuOpen}<button class="scrim" aria-label="Close menu" tabindex="-1" onclick={() => (menuOpen = false)}></button>{/if}

  <nav id="main-nav" aria-label="Library" class:open={menuOpen}>
    <div class="brand"><Logo title="LIBRARY" /></div>
    {#each nav as item}
      <a href="#/{item.id}" class={{ current: route === item.id }} aria-current={route === item.id ? 'page' : undefined}>
        <span>{item.name}</span>
        {#if item.id === 'analyze' && waiting}<span class="badge">{waiting}</span>{/if}
      </a>
    {/each}
    <div class="amp-label tools-label">Tools</div>
    {#each tools as tool}<a class="tool" href="#/{route}" aria-disabled="true">{tool}</a>{/each}
  </nav>

  <Stage scene={route}>
    {#if route === 'music'}
      <Library onstats={s => (waiting = s.waiting || null)} />
    {:else}
      <Placeholder title={nav.find(n => n.id === route)!.name} />
    {/if}
  </Stage>
</div>

<style>
  .shell { display: flex; flex-wrap: wrap; min-height: 100vh; background: var(--amp-bg); }
  nav {
    flex: 1 1 200px; max-width: 230px; background: var(--amp-panel); padding: 20px 14px;
    display: flex; flex-direction: column; gap: 4px;
  }
  .brand { padding: 0 10px 18px; }
  nav a {
    display: flex; justify-content: space-between; align-items: center; padding: 11px 12px;
    border-radius: var(--amp-radius); text-decoration: none; font-weight: 600; font-size: 15px;
    color: var(--amp-text-soft);
  }
  nav a:hover { color: var(--amp-text); background: var(--amp-raised-low); }
  nav a.current { background: #1f2633; color: var(--amp-text); }
  .badge { font-size: 12px; color: var(--amp-accent); }
  .tools-label { padding: 20px 12px 6px; }
  nav a.tool { padding: 8px 12px; font-weight: 400; font-size: 14px; color: var(--amp-text-muted); border-radius: 8px; }
  .topbar, .scrim { display: none; }

  /* Phones: the nav hides behind the logo and drops down from the top. */
  @media (max-width: 720px) {
    .shell { flex-direction: column; flex-wrap: nowrap; --amp-topbar-h: 54px; }
    .brand { display: none; }
    .topbar {
      display: flex; align-items: center; gap: 12px; position: sticky; top: 0; z-index: 31; height: var(--amp-topbar-h); box-sizing: border-box;
      padding: 10px 14px; background: var(--amp-panel); border-bottom: 1px solid var(--amp-raised-low);
    }
    .menu-button {
      display: flex; align-items: center; gap: 6px; padding: 6px 8px; margin-left: -8px;
      border: 0; border-radius: 10px; background: none; color: inherit; cursor: pointer;
    }
    .chevron {
      width: 16px; height: 16px; fill: none; stroke: var(--amp-text-muted); stroke-width: 2.6; stroke-linecap: round;
      transition: transform var(--amp-dur) var(--amp-ease-in-out);
    }
    .chevron.open { transform: rotate(180deg); }
    .here { margin-left: auto; font-weight: 700; color: var(--amp-text-soft); }
    .scrim {
      display: block; position: fixed; inset: 0; z-index: 29; border: 0;
      background: #05070acc; animation: fade-in var(--amp-dur) var(--amp-ease-out);
    }
    nav {
      position: fixed; top: var(--amp-topbar-h); left: 0; right: 0; z-index: 30; max-width: none;
      max-height: calc(85vh - var(--amp-topbar-h)); overflow-y: auto;
      padding: 16px 14px 20px; border-radius: 0 0 20px 20px; box-shadow: 0 24px 60px #000c;
      transform: translateY(calc(-100% - var(--amp-topbar-h))); visibility: hidden;
      transition: transform var(--amp-dur-slow) var(--amp-ease-in-out), visibility 0s linear var(--amp-dur-slow);
    }
    nav.open {
      transform: none; visibility: visible;
      transition: transform var(--amp-dur-slow) var(--amp-ease-out), visibility 0s;
    }
  }
  @keyframes fade-in { from { opacity: 0 } }
  @media (prefers-reduced-motion: reduce) {
    nav, nav.open, .chevron { transition: none; }
    .scrim { animation: none; }
  }
</style>
