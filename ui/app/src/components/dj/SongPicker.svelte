<script lang="ts">
  // Load a song onto a deck. Search the library; Listen plays it on the headphones output only.
  import { Dialog, SearchField } from '@amp/kit'
  import type { SongRow } from '@amp/api/library'
  import { call } from '../../lib/engine'
  import { dj } from '../../lib/dj.svelte'
  interface Props { open: boolean, deck: 'a' | 'b', onclose: () => void, pad?: number | null }
  let { open, deck = $bindable(), onclose, pad = null }: Props = $props()
  // With `pad`, this picks a sound for a sampler pad (30 s or less) instead of a deck.
  const forPad = $derived(pad !== null && pad !== undefined)
  let query = $state('')
  let rows: SongRow[] = $state([])
  let total = $state(0)
  let phase: 'loading' | 'ready' | 'error' = $state('loading')
  let listening: string | null = $state(null)
  let retry = $state(0)

  $effect(() => {
    if (!open) return
    const q = query.trim()
    void retry
    phase = 'loading'
    let current = true
    const timer = setTimeout(async () => {
      try {
        const page = await call<{ songs: SongRow[], total: number }>('library', 'songs', { query: q || undefined, offset: 0, limit: 60 })
        if (!current) return
        rows = page.songs; total = page.total; phase = 'ready'
      } catch { if (current) phase = 'error' }
    }, q ? 180 : 0)
    return () => { current = false; clearTimeout(timer) }
  })
  $effect(() => { if (!open && listening) { call('dj', 'stop_preview').catch(() => {}); listening = null } })

  async function listen(id: string) {
    if (listening === id) { await call('dj', 'stop_preview').catch(() => {}); listening = null; return }
    if (await dj.act('dj', 'preview', { song: id }, 'Couldn\'t play that on the headphones output.')) listening = id
  }
  async function load(id: string) {
    if (forPad) { const r = rows.find(x => x.id === id); if (await dj.loadPad(pad!, id, r?.title ?? 'Sound')) onclose(); return }
    if (await dj.load_(deck, id)) onclose()
  }
</script>

<Dialog {open} title={forPad ? `Sound for pad ${pad! + 1}` : 'Load a song'} {onclose} width={620}>
  <div class="top">
    <SearchField bind:value={query} placeholder="Search songs or artists" label="Search songs to load" />
    {#if !forPad}<div class="which" role="radiogroup" aria-label="Load onto">
      {#each ['a', 'b'] as const as d}
        <button role="radio" aria-checked={deck === d} class:on={deck === d} style:--deck="var(--amp-deck-{d})" onclick={() => (deck = d)}>Deck {d.toUpperCase()}</button>
      {/each}
    </div>{/if}
  </div>
  {#if forPad}<p class="hint">Pick a short sound, 30 seconds or less. Make one in Lab, or pick a short song.</p>{/if}
  {#if phase === 'error'}<p class="empty">Couldn't search the library. <button class="link" onclick={() => retry++}>Try again</button></p>
  {:else if phase === 'loading'}<p class="empty" role="status">Searching…</p>
  {:else if !rows.length}<p class="empty">{query ? `No songs match “${query}”.` : 'Your library is empty. Add music in Library first.'}</p>
  {:else}
    <ul>
      {#each rows as r (r.id)}
        <li>
          <div class="info"><b>{r.title}</b><span>{r.artist ?? 'Unknown artist'}</span></div>
          <span class="facts">{r.bpm ? Math.round(r.bpm) : '–'} · {r.key ?? '–'}{r.energy != null ? ` · E${r.energy}` : ''}</span>
          <button class="ghost" class:on={listening === r.id} onclick={() => listen(r.id)} aria-label="{listening === r.id ? 'Stop' : 'Listen to'} {r.title} on headphones">{listening === r.id ? 'Stop' : 'Listen'}</button>
          <button class="go" style:--deck="var(--amp-deck-{deck})" style:--on-deck="var(--amp-on-deck-{deck})" onclick={() => load(r.id)} aria-label={forPad ? `Use ${r.title} on pad ${pad! + 1}` : `Load ${r.title} onto deck ${deck.toUpperCase()}`}>{forPad ? 'Use' : `Load ${deck.toUpperCase()}`}</button>
        </li>
      {/each}
    </ul>
    {#if total > rows.length}<p class="more">Showing {rows.length} of {total}. Search to narrow it down.</p>{/if}
  {/if}
</Dialog>

<style>
  .top { display: flex; gap: 10px; align-items: center; margin-bottom: 10px; }
  .top :global(.search), .top > :global(:first-child) { flex: 1; }
  .which { display: flex; gap: 4px; }
  button { font: inherit; font-size: 13px; font-weight: 600; padding: 7px 11px; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-raised-low); color: var(--amp-text); cursor: pointer; white-space: nowrap; }
  .which button.on { background: var(--deck); color: var(--amp-bg-deep); border-color: var(--deck); }
  ul { list-style: none; margin: 0; padding: 0; max-height: min(55vh, 480px); overflow: auto; }
  li { display: flex; align-items: center; gap: 10px; padding: 8px 4px; border-bottom: 1px solid var(--amp-line); }
  .info { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .info b, .info span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .info span, .facts, .more, .empty { font-size: 12px; color: var(--amp-text-dim); }
  .facts { font-variant-numeric: tabular-nums; white-space: nowrap; }
  .ghost { background: transparent; }
  .ghost.on { color: var(--amp-accent); border-color: var(--amp-accent); }
  .go { background: var(--deck); color: var(--on-deck); border-color: var(--deck); }
  .link { background: none; border: 0; padding: 0; color: var(--amp-accent); text-decoration: underline; }
  .empty { padding: 24px 4px; }
  .hint { margin: 0 0 8px; font-size: 12px; color: var(--amp-text-dim); }
</style>
