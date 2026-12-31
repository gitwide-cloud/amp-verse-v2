<script lang="ts">
  // Music: the player on top, the whole Library underneath (same tabs and screens as Library), plus the
  // player's own tab, Up next. One library everywhere.
  import BookNotes from '../components/BookNotes.svelte'
  import ResumePlayback from '../components/ResumePlayback.svelte'
  import OutputPicker from '../components/OutputPicker.svelte'
  import MeBadge from '../components/MeBadge.svelte'
  import NowPlaying from '../components/NowPlaying.svelte'
  import LibraryHub from './LibraryHub.svelte'
  import { call } from '../lib/engine'
  import { installed } from '../lib/modules.svelte'
  import { dj } from '../lib/dj.svelte'
  import MoodPicker from '../components/MoodPicker.svelte'
  import { moodSkips } from '../lib/moods'
  import { vibeFor, vibeGroups } from '../lib/vibes'
  import { sendStation } from '../lib/songStation'
  import { onMount } from 'svelte'
  import RadioFeedback from '../components/RadioFeedback.svelte'
  import { likes } from '../lib/likes.svelte'
  import { playbackSessions } from '../lib/playbackSessions.svelte'
  import { player } from '../lib/player.svelte'
  import { songInfos, type SongInfo } from '../lib/songs'
  import { edits } from '../components/EditSong.svelte'
  import SongActions from '../components/SongActions.svelte'

  let { tab = 'songs', onstats }: { tab?: string, onstats?: (s: { waiting: number }) => void } = $props()
  let note = $state('')
  const fail = (e: unknown) => (note = (e as Error).message)

  onMount(() => likes.start())
  let sending = $state(false)
  async function sendToAi() {
    if (sending || player.now?.kind !== 'song') return
    sending = true
    note = ''
    try {
      const source = player.listSource
      if (source?.songs.has(player.now.id)) {
        await dj.openAi(source.id, source.kind, dj.prefs.style, source.owner ? { owner: source.owner, name: source.name } : null)
      } else await sendStation(player.now, 'DJ AI')
    }
    catch (e) { fail(e) }
    finally { sending = false }
  }

  // Up next: titles for the first 200 only (a 20,000-song queue kept the Library busy).
  let queueRows: SongInfo[] = $state([])
  $effect(() => { if (tab !== 'queue') return; void edits.revision; const q = player.queue.slice(0, 200); const t = setTimeout(() => songInfos(q).then(r => (queueRows = r)).catch(fail), 120); return () => clearTimeout(t) })
</script>

<main class="music">
  <header class="mhead"><h1>Music</h1><span class="grow"></span>
    <span class="on">Playing on: <OutputPicker showJoin /></span><MeBadge size={30} withName /></header>
  {#if playbackSessions.available}
    {#each playbackSessions.sessions.filter(s => s.playing) as session (session.device)}
      <div class="elsewhere"><b>Playing on {session.name}</b> · {session.title}{session.artist ? ' — ' + session.artist : ''}</div>
    {/each}
  {/if}
  <NowPlaying />
  {#if player.listSource?.kind==='smart' && !player.listSource.owner && player.now?.kind==='song' && player.listSource.songs.has(player.now.id)}
    <RadioFeedback id={player.listSource.id} song={player.now.id} title={player.now.title} compact={false}/>
  {/if}

  {#if likes.error}<span class="amp-error" role="alert">{likes.error}</span>{/if}
  <BookNotes />
  {#if player.interrupted}
    <div role="status">Stream interrupted. <button class="amp-btn small" onclick={() => player.toggle().catch(fail)}>Retry from here</button></div>
  {:else}
    <ResumePlayback owner="music" />
  {/if}
  {#if player.now?.kind === 'song' || !player.now}
    <MoodPicker onchange={() => { if (dj.auto) void dj.act('dj.ai', 'set_vibe', { energy_style: dj.prefs.style, mood_skips: moodSkips() }) }} />
  {/if}
  {#if installed.has('dj') && player.now?.kind === 'song'}
    <div class="handoff">
      <label>Vibe
        <select aria-label="DJ AI vibe" disabled={sending} value={vibeFor(dj.prefs.style).id} onchange={async e => {
          const style = vibeFor(e.currentTarget.value).id
          if (dj.auto && !await dj.act('dj.ai', 'set_vibe', { energy_style: style, mood_skips: moodSkips() })) {
            note = 'Could not change the active mix.'
            return
          }
          dj.setPrefs({ style })
        }}>
          {#each vibeGroups as group}
            <optgroup label={group.name}>
              {#each group.vibes as v}<option value={v.id}>{v.name}</option>{/each}
            </optgroup>
          {/each}
        </select>
      </label>
      <button class="amp-btn small primary" disabled={sending} onclick={sendToAi}>{sending ? 'Sending…' : 'Send to DJ AI'}</button>
    </div>
  {/if}
  {#if note}<span class="amp-error" role="status">{note}</span>{/if}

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
  .handoff, .handoff label { display:flex; align-items:center; gap:8px; flex-wrap:wrap }
  .handoff button { flex:1; white-space:nowrap }
  .handoff select { background:var(--amp-panel); color:inherit; border:1px solid var(--amp-line); border-radius:8px; padding:8px; min-height:44px }
  .elsewhere { font-size: 14px; overflow-wrap: anywhere; }
  .mhead { display: flex; flex-wrap: wrap; align-items: center; gap: 12px; }
  .mhead h1 { margin: 0; font-size: 40px; font-weight: 800; letter-spacing: -.5px; }
  .grow { flex: 1; }
  .on { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; font-size: 13px; font-weight: 600; color: var(--amp-text-soft); }
  .music { flex: 1 1 600px; min-width: 0; padding: 14px 24px 0; display: flex; flex-direction: column; gap: 12px; }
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
  @media (max-width: 720px) { .on { order: 1; width: 100%; } .music { padding: 12px 12px 0; } .lib { margin: 0 -12px; } .queue { padding: 10px 12px; } }
</style>
