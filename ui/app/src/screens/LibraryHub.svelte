<script lang="ts" module>
  export type Tab = 'songs' | 'playlists' | 'podcasts' | 'analysis' | 'folders' | 'tools'
  export const tabs: { id: Tab, name: string }[] = [
    { id: 'songs', name: 'Songs' }, { id: 'playlists', name: 'Playlists' }, { id: 'podcasts', name: 'Podcasts' },
    { id: 'analysis', name: 'Analysis' }, { id: 'folders', name: 'Folders' }, { id: 'tools', name: 'Tools' },
  ]
</script>

<script lang="ts">
  // The Library module: nearly every library feature, one tab each. Its sub-engines are
  // Library, Playlists, Podcasts and Genius.
  import Library from './Library.svelte'
  import Playlists from './Playlists.svelte'
  import Podcasts from './Podcasts.svelte'
  import Analysis from './Analysis.svelte'
  import Folders from './Folders.svelte'
  import Tools from './Tools.svelte'

  let { tab, onstats }: { tab: Tab, onstats?: (s: { waiting: number }) => void } = $props()
</script>

<div class="hub">
  <nav class="tabs" aria-label="Library sections">
    {#each tabs as t}<a href="#/library/{t.id}" class:on={tab === t.id} aria-current={tab === t.id ? 'page' : undefined}>{t.name}</a>{/each}
  </nav>
  <div class="body">
    {#if tab === 'songs'}<Library {onstats} />
    {:else if tab === 'playlists'}<Playlists />
    {:else if tab === 'podcasts'}<Podcasts />
    {:else if tab === 'analysis'}<div class="pad"><Analysis /></div>
    {:else if tab === 'folders'}<div class="pad"><Folders /></div>
    {:else}<div class="pad"><Tools /></div>{/if}
  </div>
</div>

<style>
  .hub { flex: 1 1 600px; min-width: 0; display: flex; flex-direction: column; }
  .tabs { display: flex; gap: 4px; padding: 14px 20px 0; overflow-x: auto; scrollbar-width: none; }
  .tabs a { padding: 9px 14px; border-radius: var(--amp-radius-pill); text-decoration: none; color: var(--amp-text-soft); font-weight: 700; font-size: 14px; white-space: nowrap; }
  .tabs a:hover { background: var(--amp-raised-low); color: var(--amp-text); }
  .tabs a.on { background: var(--amp-text); color: var(--amp-bg-deep); }
  .body { flex: 1; display: flex; min-width: 0; }
  .body > :global(*) { flex: 1; min-width: 0; }
  .pad { padding: 20px; }
  @media (max-width: 720px) { .tabs { padding: 10px 12px 0; } .pad { padding: 12px; } }
</style>
