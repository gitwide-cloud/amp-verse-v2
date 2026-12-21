<script lang="ts">
  // Desktop and web shell: left nav, then the current screen.
  // Phone and TV layouts come later and use the same screens.
  import Library from './screens/Library.svelte'
  import Placeholder from './screens/Placeholder.svelte'
  import { Stage } from '@amp/kit'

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
</script>

<svelte:window onhashchange={() => (route = fromHash())} />

<div class="shell">
  <nav aria-label="Library">
    <div class="brand amp-display">ϟ AMP LIBRARY</div>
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
  .brand { font-size: 18px; letter-spacing: 1.5px; color: var(--amp-accent); padding: 0 10px 18px; }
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
</style>
