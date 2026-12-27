<script lang="ts">
  // Music: the player on top, the whole Library underneath (same tabs and screens as Library), plus the
  // player's own tab, Up next, and its Mix setting. One library everywhere.
  import BookNotes from '../components/BookNotes.svelte'
  import ResumePlayback from '../components/ResumePlayback.svelte'
  import OutputPicker from '../components/OutputPicker.svelte'
  import MeBadge from '../components/MeBadge.svelte'
  import NowPlaying from '../components/NowPlaying.svelte'
  import LibraryHub from './LibraryHub.svelte'
  import { call } from '../lib/engine'
  import { player } from '../lib/player.svelte'
  import { songInfos, type SongInfo } from '../lib/songs'
  import SongActions from '../components/SongActions.svelte'

  let { tab = 'songs', onstats }: { tab?: string, onstats?: (s: { waiting: number }) => void } = $props()
  let note = $state('')
  const fail = (e: unknown) => (note = (e as Error).message)

  // The player's mixing modes (the DJ add-on adds Amped⚡ ones). Crossfade Hype 3 s, Steady 6 s,
  // Chill 10 s; with player.set_mix_style the mix-in cues, filters and loudness. Never picks songs.
  type Mix = 'off' | 'hype' | 'steady' | 'chill'
  const MIXES: { id: Mix, name: string, fade: number }[] = [
    { id: 'off', name: 'Off', fade: 0 }, { id: 'hype', name: 'Hype', fade: 3 },
    { id: 'steady', name: 'Steady', fade: 6 }, { id: 'chill', name: 'Chill', fade: 10 },
  ]
  const MIX_KEY = 'amp.player.mix'
  let mix: Mix = $state(readMix())
  function readMix(): Mix { try { const v = localStorage.getItem(MIX_KEY); return MIXES.some(m => m.id === v) ? v as Mix : 'off' } catch { return 'off' } }
  async function setMix(m: Mix) {
    mix = m
    try { localStorage.setItem(MIX_KEY, m) } catch { /* private mode */ }
    try { await call('player', 'set_crossfade', { seconds: MIXES.find(x => x.id === m)!.fade }) } catch { note = 'Couldn\'t change how songs mix.' }
    call('player', 'set_mix_style', { style: m }).catch(() => { /* older engines: the crossfade is enough */ })
  }

  // Up next: titles for the first 200 only (a 20,000-song queue kept the Library busy).
  let queueRows: SongInfo[] = $state([])
  $effect(() => { if (tab !== 'queue') return; const q = player.queue.slice(0, 200); const t = setTimeout(() => songInfos(q).then(r => (queueRows = r)).catch(fail), 120); return () => clearTimeout(t) })
</script>

<main class="music">
  <header class="mhead"><h1>Music</h1><span class="grow"></span>
    <span class="on">Playing on: <OutputPicker /></span><MeBadge size={30} withName /></header>
  <NowPlaying />
  <BookNotes />
  <ResumePlayback owner="music" />
  <div class="opts">
    <label class="mix" title="How songs flow into each other">Mix
      <select class="amp-field" value={mix} onchange={e => setMix(e.currentTarget.value as Mix)} aria-label="Mix mode">
        {#each MIXES as m}<option value={m.id}>{m.name}</option>{/each}
      </select>
    </label>
    <span class="mixnote">{mix === 'off' ? 'Songs play one after another.' : `DJ⚡Ai blends songs in ${MIXES.find(x => x.id === mix)?.name} mode.`}</span>
    {#if note}<span class="amp-error" role="status">{note}</span>{/if}
  </div>

  <section class="lib" aria-label="Your music">
    <LibraryHub {tab} {onstats} base="#/music/" extra={[{ id: 'queue', name: 'Up next' }]} hide={['crates', 'books', 'backups']}>
      {#snippet children(t)}
        {#if t === 'queue'}
          <div class="queue">
            {#if !queueRows.length}<p class="calm">Nothing queued. Play a song or playlist.</p>{/if}
            <ol class="rows">
              {#each queueRows as r, i (i + r.id)}
                <li><button class="row" class:now={player.queueIndex === i} onclick={() => call('player', 'play', { queue_index: i }).catch(fail)}>
                  <span class="n">{i + 1}</span><span class="t"><span class="title">{r.title}</span><span class="sub">{r.artist}</span></span></button>
                  {#if !r.missing}<SongActions id={r.id} title={r.title} artist={r.artist} size={36} onsay={m => (note = m)} />{/if}
                  <button class="x" aria-label="Remove {r.title} from the queue" onclick={() => call('player', 'remove', { queue_index: i }).catch(fail)}>✕</button></li>
              {/each}
            </ol>
            {#if player.queue.length > queueRows.length}<p class="calm">…and {(player.queue.length - queueRows.length).toLocaleString()} more in the queue.</p>{/if}
          </div>
        {/if}
      {/snippet}
    </LibraryHub>
  </section>
</main>

<style>
  .mhead { display: flex; align-items: center; gap: 12px; }
  .mhead h1 { margin: 0; font-size: 40px; font-weight: 800; letter-spacing: -.5px; }
  .grow { flex: 1; }
  .on { display: flex; align-items: center; gap: 6px; font-size: 13px; font-weight: 600; color: var(--amp-text-soft); }
  .mixnote { font-size: 13px; color: var(--amp-text-muted); }
  .music { flex: 1 1 600px; min-width: 0; padding: 14px 24px 0; display: flex; flex-direction: column; gap: 12px; }
  .opts { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; }
  .mix { display: flex; align-items: center; gap: 6px; font-size: 13px; color: var(--amp-text-muted); }
  .mix select { font-size: 13px; padding: 6px 8px; }
  .lib { display: flex; min-width: 0; margin: 0 -20px; }
  .lib > :global(.hub) { flex: 1; }
  .queue { padding: 12px 20px; }
  .rows { list-style: none; margin: 0; padding: 0; }
  .rows li { display: flex; align-items: center; border-top: 1px solid var(--amp-line); }
  .row { flex: 1; min-width: 0; display: flex; align-items: center; gap: 12px; padding: 8px 6px; border: 0; background: none; color: var(--amp-text); text-align: left; cursor: pointer; border-radius: 8px; font: 14px var(--amp-font); }
  .row:hover { background: var(--amp-raised-low); }
  .row.now .title { color: var(--amp-accent); }
  .n { width: 26px; text-align: right; color: var(--amp-text-dim); font-size: 13px; flex: none; }
  .t { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .title { font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .sub { font-size: 12px; color: var(--amp-text-muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .x { width: 32px; height: 32px; border: 0; border-radius: 8px; background: none; color: var(--amp-text-muted); cursor: pointer; }
  .calm { color: var(--amp-text-muted); margin: 6px 4px; }
  @media (max-width: 720px) { .music { padding: 12px 12px 0; } .lib { margin: 0 -12px; } .queue { padding: 10px 12px; } }
</style>
