<script lang="ts">
  // The mockup's song browser under the decks: Fits next (songs that mix well with what's
  // playing), Requests, and the Library, with Preview (headphones) and load to A or B.
  import { SearchField } from '@amp/kit'
  import type { SongRow } from '@amp/api/library'
  import { call } from '../../lib/engine'
  import { dj } from '../../lib/dj.svelte'
  import { tileColor } from '../../lib/library'
  type Tab = 'fits' | 'req' | 'lib'
  let tab: Tab = $state('fits')
  let query = $state('')
  let pool: SongRow[] = $state([])
  let found: SongRow[] = $state([])
  let listening: string | null = $state(null)
  let timer: ReturnType<typeof setTimeout> | undefined

  async function loadPool() {
    try { pool = (await call<{ songs: SongRow[] }>('library', 'songs', { offset: 0, limit: 400 })).songs } catch { pool = [] }
  }
  $effect(() => { loadPool() })
  $effect(() => {
    const q = query.trim()
    clearTimeout(timer)
    if (!q) { found = []; return }
    if (tab === 'fits') tab = 'lib'
    timer = setTimeout(async () => { try { found = (await call<{ songs: SongRow[] }>('library', 'songs', { query: q, offset: 0, limit: 60 })).songs } catch { found = [] } }, 180)
  })

  // What's playing now: the deck that's live, else A.
  const master = $derived(dj.state ? (['a', 'b'] as const).find(d => dj.state![d].playing) ?? 'a' : 'a')
  const now = $derived(dj.state?.[master].song ? pool.find(s => s.id === dj.state![master].song) : undefined)
  const nowBpm = $derived(dj.state?.[master].bpm ? dj.state![master].bpm! * dj.state![master].rate : now?.bpm ?? null)
  // Camelot: same number, ±1, or the relative major/minor.
  function keyFit(a: string | null, b: string | null): 'yes' | 'near' | 'no' | null {
    const m = (k: string | null) => k?.match(/^(\d{1,2})([AB])$/)
    const x = m(a), y = m(b); if (!x || !y) return null
    const n1 = +x[1], n2 = +y[1], d = Math.min(Math.abs(n1 - n2), 12 - Math.abs(n1 - n2))
    if (d === 0) return 'yes'
    if (d === 1 && x[2] === y[2]) return 'yes'
    return d <= 2 ? 'near' : 'no'
  }
  const fits = $derived.by(() => {
    if (!now) return []
    const onDecks = new Set([dj.state?.a.song, dj.state?.b.song])
    return pool.filter(s => !onDecks.has(s.id) && s.bpm).map(s => {
      const tempo = nowBpm ? ((s.bpm! - nowBpm) / nowBpm) * 100 : 0
      const k = keyFit(now.key, s.key)
      const e = now.energy != null && s.energy != null ? s.energy - now.energy : null
      const score = Math.abs(tempo) * 2 + (k === 'yes' ? 0 : k === 'near' ? 3 : k === 'no' ? 8 : 4) + (e == null ? 2 : Math.abs(e) > 2 ? 4 : 0)
      return { s, tempo, k, e, score }
    }).filter(x => Math.abs(x.tempo) <= 8).sort((a, b) => a.score - b.score).slice(0, 8)
  })
  async function preview(id: string) {
    if (listening === id) { await call('dj', 'stop_preview').catch(() => {}); listening = null; return }
    if (await dj.act('dj', 'preview', { song: id }, 'Couldn\'t play that on the headphones.')) listening = id
  }
  const requests = $derived(dj.requests)
  const title = (id: string) => dj.songs[id]?.title ?? pool.find(s => s.id === id)?.title ?? '…'
  const artist = (id: string) => dj.songs[id]?.artist ?? pool.find(s => s.id === id)?.artist ?? ''
</script>

<section class="browser" aria-label="Songs">
  <div class="top">
    <div class="tabs" role="tablist" aria-label="Song browser">
      <button role="tab" aria-selected={tab === 'fits'} class:on={tab === 'fits'} onclick={() => (tab = 'fits')}>Fits next</button>
      <button role="tab" aria-selected={tab === 'req'} class:on={tab === 'req'} onclick={() => (tab = 'req')}>Requests{requests.length ? ` · ${requests.length}` : ''}</button>
      <button role="tab" aria-selected={tab === 'lib'} class:on={tab === 'lib'} onclick={() => (tab = 'lib')}>Library</button>
    </div>
    <span class="grow"></span>
    <div class="find"><SearchField bind:value={query} placeholder="Find a song" label="Find a song" /></div>
  </div>

  {#snippet card(s: SongRow, chips: { label: string, tone: 'ok' | 'warn' | 'muted' }[])}
    <li class="card">
      <div class="head">
        <span class="tile" style:background={s.art ? `center/cover url("${s.art}")` : tileColor(s.id)}></span>
        <div class="names"><b title={s.title}>{s.title}</b><span>{s.artist ?? 'Unknown artist'} · {s.bpm ? Math.round(s.bpm) : '–'} · {s.key ?? '–'}</span></div>
      </div>
      {#if chips.length}<div class="chips">{#each chips as c}<span class="chip {c.tone}">{c.label}</span>{/each}</div>{/if}
      <div class="row">
        <button class="pv" class:on={listening === s.id} onclick={() => preview(s.id)}>{listening === s.id ? 'Stop' : 'Preview'}</button>
        <button class="ld a" onclick={() => dj.load_('a', s.id)} aria-label="Load {s.title} on deck A">A</button>
        <button class="ld b" onclick={() => dj.load_('b', s.id)} aria-label="Load {s.title} on deck B">B</button>
      </div>
    </li>
  {/snippet}

  {#if tab === 'fits'}
    {#if !now}<p class="empty">Play a song on a deck to see what mixes well after it.</p>
    {:else if !fits.length}<p class="empty">Nothing in your library is close in tempo yet. Analysed songs show up here.</p>
    {:else}
      <ul class="cards">
        {#each fits as f (f.s.id)}
          {@render card(f.s, [
            { label: f.k === 'yes' ? 'Key ✓' : f.k === 'near' ? 'Key ~' : f.k === 'no' ? 'Key ✗' : 'Key ?', tone: f.k === 'yes' ? 'ok' : f.k === 'no' ? 'warn' : 'muted' },
            { label: Math.abs(f.tempo) < 0.5 ? 'Tempo ✓' : `Tempo ${f.tempo > 0 ? '+' : '−'}${Math.abs(f.tempo).toFixed(0)}%`, tone: Math.abs(f.tempo) < 3 ? 'ok' : 'warn' },
            { label: f.e == null ? 'Energy ?' : f.e === 0 ? 'Same energy' : f.e > 0 ? 'Energy ↑' : 'Energy ↓', tone: f.e == null ? 'muted' : Math.abs(f.e) <= 2 ? 'ok' : 'warn' },
          ])}
        {/each}
      </ul>
    {/if}
  {:else if tab === 'req'}
    {#if !requests.length}<p class="empty">No requests. Guests send them from Remote.</p>
    {:else}
      <ul class="cards">
        {#each requests as r (r.id)}
          <li class="card">
            <div class="head"><span class="tile" style:background={tileColor(r.song)}></span><div class="names"><b>{title(r.song)}</b><span>{artist(r.song)} · from {r.from}</span></div></div>
            <div class="row">
              <button class="pv" onclick={() => dj.request('play_next', r.id)}>Play next</button>
              <button class="pv" onclick={() => dj.request('mix_now', r.id)}>Mix now</button>
              <button class="ld x" onclick={() => dj.request('remove_request', r.id)} aria-label="Remove request">✕</button>
            </div>
          </li>
        {/each}
      </ul>
    {/if}
  {:else}
    {@const list = query.trim() ? found : pool.slice(0, 40)}
    {#if !list.length}<p class="empty">{query.trim() ? `No songs match “${query}”.` : 'Your library is empty. Add music in Library first.'}</p>
    {:else}<ul class="cards">{#each list as s (s.id)}{@render card(s, [])}{/each}</ul>{/if}
  {/if}
</section>

<style>
  .browser { display: flex; flex-direction: column; gap: 12px; padding: 16px 24px 24px; background: color-mix(in srgb, var(--amp-panel) 70%, transparent); border-top: 1px solid var(--amp-line); }
  .top { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .tabs { display: flex; gap: 4px; }
  .tabs button { height: 36px; padding: 0 16px; border-radius: 999px; border: 0; background: transparent; color: var(--amp-text-soft); font: inherit; font-weight: 700; cursor: pointer; }
  .tabs button.on { background: var(--amp-text); color: var(--amp-bg-deep, var(--amp-bg)); }
  .grow { flex: 1; }
  .find { flex: 0 1 340px; }
  .cards { list-style: none; margin: 0; padding: 0; display: grid; grid-template-columns: repeat(auto-fill, minmax(250px, 1fr)); gap: 10px; }
  .card { display: flex; flex-direction: column; gap: 10px; padding: 12px; border-radius: 14px; background: var(--amp-panel); border: 1px solid var(--amp-line); }
  .head { display: flex; gap: 10px; align-items: center; min-width: 0; }
  .tile { width: 48px; height: 48px; border-radius: 8px; flex: none; }
  .names { display: flex; flex-direction: column; min-width: 0; }
  .names b, .names span { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .names span { font-size: 12px; color: var(--amp-text-dim); }
  .chips { display: flex; gap: 6px; flex-wrap: wrap; }
  .chip { font-size: 11px; font-weight: 700; padding: 3px 7px; border-radius: 6px; }
  .chip.ok { background: color-mix(in srgb, var(--amp-ok, var(--amp-accent-green)) 15%, transparent); color: var(--amp-ok, var(--amp-accent-green)); }
  .chip.warn { background: color-mix(in srgb, var(--amp-warn) 15%, transparent); color: var(--amp-warn-soft); }
  .chip.muted { background: var(--amp-raised-low); color: var(--amp-text-dim); }
  .row { display: flex; gap: 6px; }
  .row button { height: 34px; border-radius: 8px; font: inherit; font-weight: 700; cursor: pointer; }
  .pv { flex: 1; border: 1px solid var(--amp-border); background: transparent; color: var(--amp-text); }
  .pv.on { border-color: var(--amp-accent); color: var(--amp-accent); }
  .ld { width: 44px; border: 0; font-weight: 800; }
  .ld.a { background: var(--amp-deck-a); color: var(--amp-on-deck-a); }
  .ld.b { background: var(--amp-deck-b); color: var(--amp-on-deck-b); }
  .ld.x { background: var(--amp-raised-low); color: var(--amp-text-soft); }
  .empty { margin: 4px 0; font-size: 13px; color: var(--amp-text-dim); }
</style>
