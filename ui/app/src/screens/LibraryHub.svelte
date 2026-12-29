<script lang="ts" module>
  import { installed } from '../lib/modules.svelte'
  export type Tab = 'songs' | 'playlists' | 'crates' | 'books' | 'analysis' | 'backups' | 'folders' | 'tools'
  export const tabs: { id: Tab, name: string }[] = [
    { id: 'songs', name: 'Songs' }, { id: 'playlists', name: 'Playlists' }, { id: 'crates', name: 'Crates' }, { id: 'books', name: 'Books' },
    { id: 'analysis', name: 'Analysis' }, { id: 'backups', name: 'Backups' }, { id: 'folders', name: 'Folders' }, { id: 'tools', name: 'Tools' },
  ]
  export function libraryTabs() {
    return tabs.filter(t => t.id !== 'books' || installed.has('bookshelf'))
  }
</script>

<script lang="ts">
  import ScanChip from '../components/ScanChip.svelte'
  import ResumePlayback from '../components/ResumePlayback.svelte'
  // The Library module: nearly every library feature, one tab each. Its sub-engines are
  // Library, Playlists and Genius.
  import Bookshelf from './Bookshelf.svelte'
  import Library from './Library.svelte'
  import Playlists from './Playlists.svelte'
  import Analysis from './Analysis.svelte'
  import LibrarySetup from '../components/LibrarySetup.svelte'
  import Folders from './Folders.svelte'
  import Backups from './Backups.svelte'
  import Tools from './Tools.svelte'
  import MeBadge from '../components/MeBadge.svelte'
  import { libSearch } from '../lib/lib-search.svelte'
  import type { Snippet } from 'svelte'
  // The same Library everywhere (Pedro's rule): the Player shows this hub under Now Playing, with its
  // own tabs (Up next) added in front via `extra` and drawn by `children`.
  let { tab, onstats, base = '#/library/', extra = [], children, hide = [] }: {
    tab: string, onstats?: (s: { waiting: number }) => void, base?: string,
    extra?: { id: string, name: string }[], children?: Snippet<[string]>, hide?: string[],
  } = $props()
  // Books is the Bookshelf add-on's library (issue 360): shown when it's installed.
  // Music puts Up next last (issue 360 Music mockup).
  const shown = $derived([...libraryTabs().filter(t => !hide.includes(t.id)), ...extra])
  let searchEl: HTMLInputElement | undefined = $state()
  function search(e: Event) {
    libSearch.q = (e.currentTarget as HTMLInputElement).value
    if (tab !== 'songs' && !isExtra) location.hash = `${base}songs`
  }
  const isExtra = $derived(extra.some(e => e.id === tab))
</script>

<div class="hub">
  <header class="head">
    {#if !extra.length}<div class="top">
      <h1>Library</h1>
      {#if tab !== 'books' && tab !== 'songs' && tab !== 'playlists' && tab !== 'crates'}<label class="search"><svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="11" cy="11" r="7" /><path d="M20 20l-4-4" /></svg>
        <input bind:this={searchEl} type="search" value={libSearch.q} oninput={search} placeholder="Search songs and artists" aria-label="Search songs and artists" /></label>{/if}
      <span class="me"><MeBadge size={32} withName /></span>
    </div>{/if}
    <nav class="tabs" data-part="tabs" aria-label="Library sections">
      {#each shown as t}<a href={`${base}${t.id}`} class:on={tab === t.id} aria-current={tab === t.id ? 'page' : undefined}>{t.name}</a>{/each}
    </nav>
    {#if base === '#/library/'}<ScanChip />{/if}
  </header>
  {#if !extra.length && tab === 'songs'}<ResumePlayback owner="music" />{/if}
  <div class="body">
    {#if isExtra}{@render children?.(tab)}
    {:else if tab === 'songs'}<LibrarySetup /><Library {onstats} />
    {:else if tab === 'playlists'}<Playlists />
    {:else if tab === 'crates'}<Playlists crates />
    {:else if tab === 'books' && installed.has('bookshelf')}<Bookshelf textOnly />
    {:else if tab === 'analysis'}<div class="pad"><Analysis /></div>
    {:else if tab === 'backups'}<div class="pad"><Backups /></div>
    {:else if tab === 'folders'}<div class="pad"><Folders /></div>
    {:else}<div class="pad"><Tools /></div>{/if}
  </div>
</div>

<style>
  .hub { flex: 1 1 600px; min-width: 0; display: flex; flex-direction: column; }
  /* Issue 360 Library mockup: title, search and profile, then underline tabs. */
  .head { display: flex; flex-direction: column; gap: 8px; margin: 14px 24px 0; border-bottom: 1px solid var(--amp-line); }
  .top { display: flex; align-items: center; gap: 16px; flex-wrap: wrap; }
  .top h1 { margin: 0 auto 0 0; font-size: 40px; font-weight: 800; letter-spacing: -.5px; line-height: 1.1; }
  .search { height: 42px; width: 320px; max-width: 100%; border-radius: 10px; border: 1px solid var(--amp-border); display: flex; align-items: center; gap: 10px; padding: 0 14px; box-sizing: border-box; color: var(--amp-text-dim); }
  .search svg { width: 18px; height: 18px; fill: none; stroke: currentColor; stroke-width: 2; stroke-linecap: round; flex: none; }
  .search input { flex: 1; min-width: 0; border: 0; background: transparent; color: var(--amp-text); font: inherit; font-size: 15px; outline: none; }
  .search:focus-within { border-color: var(--amp-accent); }
  .tabs { display: flex; gap: 4px; overflow-x: auto; scrollbar-width: none; }
  .tabs a { height: 40px; display: flex; align-items: center; padding: 0 12px; text-decoration: none; color: var(--amp-text-soft); font-weight: 600; font-size: 15px; white-space: nowrap; border-bottom: 3px solid transparent; box-sizing: border-box; }
  .tabs a:hover { color: var(--amp-text); }
  .tabs a.on { color: var(--amp-accent); border-bottom-color: var(--amp-accent); }
  .body { flex: 1; display: flex; flex-wrap: wrap; align-content: flex-start; min-width: 0; }
  .body > :global(*) { flex: 1; min-width: 0; }
  .pad { padding: 20px; }
  @media (max-width: 720px) { .head { margin: 6px 12px 0; } .top h1 { font-size: 30px; } .search, .me { display: none; } .tabs a { padding: 0 8px; } .pad { padding: 12px; } }
</style>
