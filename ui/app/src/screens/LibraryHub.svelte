<script lang="ts" module>
  export type Tab = 'songs' | 'playlists' | 'analysis' | 'folders' | 'tools'
  export const tabs: { id: Tab, name: string }[] = [
    { id: 'songs', name: 'Songs' }, { id: 'playlists', name: 'Playlists' },
    { id: 'analysis', name: 'Analysis' }, { id: 'folders', name: 'Folders' }, { id: 'tools', name: 'Tools' },
  ]
</script>

<script lang="ts">
  import ResumePlayback from '../components/ResumePlayback.svelte'
  // The Library module: nearly every library feature, one tab each. Its sub-engines are
  // Library, Playlists and Genius.
  import Library from './Library.svelte'
  import Playlists from './Playlists.svelte'
  import Analysis from './Analysis.svelte'
  import LibrarySetup from '../components/LibrarySetup.svelte'
  import Folders from './Folders.svelte'
  import Tools from './Tools.svelte'

  import type { Snippet } from 'svelte'
  // The same Library everywhere (Pedro's rule): the Player shows this hub under Now Playing, with its
  // own tabs (Up next) added in front via `extra` and drawn by `children`.
  let { tab, onstats, base = '#/library/', extra = [], children }: {
    tab: string, onstats?: (s: { waiting: number }) => void, base?: string,
    extra?: { id: string, name: string }[], children?: Snippet<[string]>,
  } = $props()
  const shown = $derived([...extra, ...tabs])
  const isExtra = $derived(extra.some(e => e.id === tab))
</script>

<div class="hub">
  <nav class="tabs" data-part="tabs" aria-label="Library sections">
    {#each shown as t}<a href="{base}{t.id}" class:on={tab === t.id} aria-current={tab === t.id ? 'page' : undefined}>{t.name}</a>{/each}
  </nav>
  {#if tab === 'songs' || tab === 'playlists'}<ResumePlayback owner="music" />{/if}
  <div class="body">
    {#if isExtra}{@render children?.(tab)}
    {:else if tab === 'songs'}<LibrarySetup /><Library {onstats} />
    {:else if tab === 'playlists'}<Playlists />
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
  .tabs a.on { background: var(--amp-text); color: var(--amp-on-text); }
  .body { flex: 1; display: flex; flex-wrap: wrap; align-content: flex-start; min-width: 0; }
  .body > :global(*) { flex: 1; min-width: 0; }
  .pad { padding: 20px; }
  @media (max-width: 720px) { .tabs { padding: 10px 12px 0; } .pad { padding: 12px; } }
</style>
