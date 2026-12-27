<script lang="ts" module>
  export type Tab = 'songs' | 'playlists' | 'analysis' | 'backups' | 'folders' | 'tools'
  export const tabs: { id: Tab, name: string }[] = [
    { id: 'songs', name: 'Songs' }, { id: 'playlists', name: 'Playlists' },
    { id: 'analysis', name: 'Analysis' }, { id: 'backups', name: 'Backups' }, { id: 'folders', name: 'Folders' }, { id: 'tools', name: 'Tools' },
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
  import Backups from './Backups.svelte'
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
    {:else if tab === 'backups'}<div class="pad"><Backups /></div>
    {:else if tab === 'folders'}<div class="pad"><Folders /></div>
    {:else}<div class="pad"><Tools /></div>{/if}
  </div>
</div>

<style>
  .hub { flex: 1 1 600px; min-width: 0; display: flex; flex-direction: column; }
  .tabs { display: flex; gap: 22px; margin: 8px 20px 0; overflow-x: auto; scrollbar-width: none; border-bottom: 1px solid var(--amp-line); }
  .tabs a { padding: 12px 0 10px; text-decoration: none; color: var(--amp-text-soft); font-weight: 600; font-size: 15px; white-space: nowrap; border-bottom: 3px solid transparent; margin-bottom: -1px; }
  .tabs a:hover { color: var(--amp-text); }
  .tabs a.on { color: var(--amp-accent); border-bottom-color: var(--amp-accent); }
  .body { flex: 1; display: flex; flex-wrap: wrap; align-content: flex-start; min-width: 0; }
  .body > :global(*) { flex: 1; min-width: 0; }
  .pad { padding: 20px; }
  @media (max-width: 720px) { .tabs { margin: 6px 12px 0; gap: 18px; } .pad { padding: 12px; } }
</style>
