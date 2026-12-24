<script lang="ts">
  // Lab: recordings (microphone, renders, and later library songs), a multitrack project editor
  // (place, trim, fade, gain, split), effects rendered into a new recording, and WAV export.
  import { onMount } from 'svelte'
  import { Pill } from '@amp/kit'
  import type { Clip, Project, Render, Timeline } from '@amp/api/lab'
  import Fader from '../components/dj/Fader.svelte'
  import Toggle from '../components/Toggle.svelte'
  import Wave from '../components/lab/Wave.svelte'
  import MakeAudiobook from '../components/lab/MakeAudiobook.svelte'
  import { installed } from '../lib/modules.svelte'
  import { call, EngineError } from '../lib/engine'
  import { RATE, clock, play, recordMic, saveWav } from '../lib/lab'

  // Lab keeps ids only; names live in this browser.
  const NAMES = 'amp.lab.names'
  let names: Record<string, string> = $state(readNames())
  function readNames() { try { return JSON.parse(localStorage.getItem(NAMES) ?? '{}') } catch { return {} } }
  function rename(id: string, name: string) { names[id] = name; try { localStorage.setItem(NAMES, JSON.stringify(names)) } catch { /* private mode */ } }

  let recordings: string[] = $state([])
  let projects: string[] = $state([])
  let waves: Record<string, Timeline> = $state({})
  let phase: 'loading' | 'ready' | 'error' = $state('loading')
  let note = $state('')
  let project = $state<Project | null>(null)
  let selected = $state<number | null>(null)
  let playhead = $state(0)
  let zoom = $state(40) // pixels per second
  let playing = $state<{ id: string, stop: () => void } | null>(null)
  let recording = $state<{ stop: () => Promise<string>, since: number } | null>(null)
  let level = $state(0)
  let now = $state(Date.now())
  let rendering = $state(false)

  const nameOf = (id: string, kind = 'Recording') => names[id] ?? `${kind} ${id.slice(0, 4)}`
  const frames = (id: string) => waves[id]?.frames ?? 0

  async function load() {
    try {
      ;[recordings, projects] = await Promise.all([call<string[]>('lab', 'recordings'), call<string[]>('lab', 'projects')])
      phase = 'ready'
      for (const r of recordings) if (!waves[r]) wave(r)
    } catch (e) { phase = e instanceof EngineError && e.missing ? 'error' : 'error' }
  }
  async function wave(id: string) { try { waves[id] = await call<Timeline>('lab', 'timeline', { recording: id }) } catch { /* shown without a waveform */ } }
  onMount(() => { load(); const t = setInterval(() => (now = Date.now()), 250); return () => { clearInterval(t); playing?.stop(); recording?.stop() } })

  let noteTimer: ReturnType<typeof setTimeout> | undefined
  function say(t: string) { note = t; clearTimeout(noteTimer); noteTimer = setTimeout(() => (note = ''), 8000) }

  // Recordings
  async function toggleMic() {
    if (recording) {
      const r = recording; recording = null; level = 0
      try { const id = await r.stop(); rename(id, `Microphone ${new Date().toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })}`); await load() }
      catch { say('The recording couldn\'t be saved.') }
      return
    }
    try { recording = { stop: await recordMic(v => (level = Math.max(v, level * 0.85))), since: Date.now() } }
    catch (e) { say(/denied|permission|NotAllowed/i.test(String(e)) ? 'AMP Verse isn\'t allowed to use the microphone. Allow it in your browser or system settings.' : 'Couldn\'t start recording. Is a microphone connected?') }
  }
  async function importSong() {
    say('Bringing a library song into Lab comes with the next engine update.')
  }
  function listen(id: string, from = 0) {
    if (playing) { const same = playing.id === id; playing.stop(); playing = null; if (same) return }
    const stop = play(id, from, f => { if (project) playhead = f }, () => (playing = null))
    playing = { id, stop }
  }
  async function exportWav(id: string) {
    try { await saveWav(id, nameOf(id).replace(/[^\p{L}\p{N} _.-]/gu, '')) } catch { say('Couldn\'t save that recording as a WAV file.') }
  }

  // Projects
  async function newProject() {
    try { project = await call<Project>('lab', 'project_create'); rename(project.project, `Project ${projects.length + 1}`); selected = null; playhead = 0; await load() }
    catch { say('Couldn\'t create a project.') }
  }
  async function open(id: string) {
    try { project = await call<Project>('lab', 'project_get', { project: id }); selected = null; playhead = 0 } catch { say('Couldn\'t open that project.') }
  }
  let saveTimer: ReturnType<typeof setTimeout> | undefined
  let saved = $state(true)
  function change(clips: Clip[]) {
    if (!project) return
    project = { ...project, clips }
    saved = false
    clearTimeout(saveTimer)
    const snapshot = $state.snapshot(project) as Project
    saveTimer = setTimeout(async () => {
      try { await call('lab', 'project_save', snapshot); saved = true }
      catch { say('That change isn\'t allowed (a clip can\'t run past its recording, or fades are longer than the clip). It wasn\'t saved.') }
    }, 400)
  }
  const tracks = $derived(project ? Math.max(4, ...project.clips.map(c => c.track + 1)) : 4)
  const end = $derived(project ? Math.max(RATE * 30, ...project.clips.map(c => c.start + c.frames)) : RATE * 30)
  const px = (f: number) => (f / RATE) * zoom
  const LANE = 90 // track names column, in pixels
  let addTrack = $state(0)
  function addClip(id: string) {
    if (!project) return
    const total = frames(id)
    if (!total) { say('That recording is still loading. Try again in a moment.'); return }
    const track = addTrack
    const start = Math.max(0, ...project.clips.filter(c => c.track === track).map(c => c.start + c.frames))
    change([...project.clips, { recording: id, track, start, offset: 0, frames: total, gain: 1, fade_in: 0, fade_out: 0 }])
    selected = project.clips.length - 1
  }
  function edit(patch: Partial<Clip>) {
    if (!project || selected == null) return
    change(project.clips.map((c, i) => i === selected ? { ...c, ...patch } : c))
  }
  function removeClip() {
    if (!project || selected == null) return
    change(project.clips.filter((_, i) => i !== selected)); selected = null
  }
  async function split() {
    if (!project || selected == null) return
    await call('lab', 'project_save', $state.snapshot(project)).catch(() => {})
    try { project = await call<Project>('lab', 'project_split', { project: project.project, index: selected, frame: Math.round(playhead) }); saved = true }
    catch { say('Put the playhead inside the selected clip, away from its fades, to split it.') }
  }
  // Drag a clip sideways to move it; snaps to 1/10 s.
  function drag(e: PointerEvent, i: number) {
    if (!project) return
    selected = i
    const c = project.clips[i], x0 = e.clientX, s0 = c.start
    const el = e.currentTarget as HTMLElement
    el.setPointerCapture(e.pointerId)
    const move = (m: PointerEvent) => {
      const delta = ((m.clientX - x0) / zoom) * RATE
      const start = Math.max(0, Math.round((s0 + delta) / (RATE / 10)) * (RATE / 10))
      if (project) project = { ...project, clips: project.clips.map((x, j) => j === i ? { ...x, start } : x) }
    }
    const up = () => { el.removeEventListener('pointermove', move); el.removeEventListener('pointerup', up); if (project) change(project.clips) }
    el.addEventListener('pointermove', move); el.addEventListener('pointerup', up)
  }
  let timeline: HTMLElement | undefined = $state()
  // Clicking the timeline, or a clip, puts the playhead there.
  function seek(e: MouseEvent) {
    if (!timeline) return
    const box = timeline.getBoundingClientRect()
    playhead = Math.max(0, ((e.clientX - box.left + timeline.scrollLeft - LANE) / zoom) * RATE)
  }
  const clip = $derived(project && selected != null ? project.clips[selected] : null)

  // Render with effects
  let fx = $state({ low: 0, mid: 0, high: 0, filter: 0, vocals: 0, drums: 0, bass: 0 })
  let echo = $state({ on: false, delay_ms: 375, decay: 0.4, repeats: 3 })
  let reverb = $state({ on: false, decay_ms: 1500, mix: 0.3 })
  let robot = $state({ on: false, hz: 120, mix: 0.6 })
  let lofi = $state({ on: false, bits: 8, hold_frames: 4 })
  let tune = $state({ on: false, key: '', strength: 0.8 })
  async function render() {
    if (!project) return
    if (!project.clips.length) { say('Add a recording to the project first.'); return }
    rendering = true
    const params: Render = {
      project: project.project,
      fx: { stems: [fx.vocals, fx.drums, fx.bass], eq_db: [fx.low, fx.mid, fx.high], filter: fx.filter },
      ...(echo.on ? { echo: { delay_ms: echo.delay_ms, decay: echo.decay, repeats: echo.repeats } } : {}),
      ...(reverb.on ? { reverb: { decay_ms: reverb.decay_ms, mix: reverb.mix } } : {}),
      ...(robot.on ? { robot: { hz: robot.hz, mix: robot.mix } } : {}),
      ...(lofi.on ? { lofi: { bits: lofi.bits, hold_frames: lofi.hold_frames } } : {}),
      ...(tune.on ? { auto_tune: { ...(tune.key ? { key: tune.key } : {}), strength: tune.strength } } : {}),
    }
    try {
      await call('lab', 'project_save', $state.snapshot(project))
      const r = await call<{ recording: string } | string>('lab', 'project_render', params)
      const id = typeof r === 'string' ? r : r.recording
      rename(id, `${nameOf(project.project, 'Project')} mix`)
      await load(); say(`Rendered “${nameOf(id)}”. It's in Recordings.`)
    } catch { say('Couldn\'t render the project. Check the effect settings and try again.') }
    rendering = false
  }
  const KEYS = ['', 'C', 'C#', 'D', 'D#', 'E', 'F', 'F#', 'G', 'G#', 'A', 'A#', 'B', 'Cm', 'C#m', 'Dm', 'D#m', 'Em', 'Fm', 'F#m', 'Gm', 'G#m', 'Am', 'A#m', 'Bm']
</script>

<div class="lab">
  {#if note}<p class="note" role="status">{note}</p>{/if}
  {#if phase === 'loading'}<p class="dim">Loading Lab…</p>
  {:else if phase === 'error'}<p class="dim">Couldn't reach Lab. <button class="link" onclick={load}>Try again</button></p>
  {:else}
  <div class="cols">
    <aside class="side">
      <section class="panel" aria-labelledby="recs">
        <header><h2 id="recs">Recordings</h2></header>
        <div class="row">
          <button class="amp-btn" class:rec={recording} onclick={toggleMic} aria-pressed={!!recording}>
            {#if recording}<span class="dot"></span>Stop · {clock(((now - recording.since) / 1000) * RATE)}{:else}Record microphone{/if}
          </button>
          <button class="amp-btn" onclick={importSong}>Add a song</button>
        </div>
        {#if recording}<div class="meter" aria-hidden="true"><span style:width="{Math.min(100, level * 100)}%"></span></div>{/if}
        <ul class="list">
          {#each recordings as r (r)}
            <li class:on={playing?.id === r}>
              <div class="wave">{#if waves[r]}<Wave peaks={waves[r].peaks} />{/if}</div>
              <div class="meta"><input class="name" value={nameOf(r)} aria-label="Recording name" onchange={e => rename(r, e.currentTarget.value)} /><span>{waves[r] ? clock(waves[r].frames) : '…'}</span></div>
              <div class="acts">
                <button class="amp-btn small" onclick={() => listen(r)}>{playing?.id === r ? 'Stop' : 'Play'}</button>
                {#if project}<button class="amp-btn small" onclick={() => addClip(r)} title="Add to track {addTrack + 1} of the open project">Add</button>{/if}
                <button class="amp-btn small ghost" onclick={() => exportWav(r)}>Save WAV</button>
              </div>
            </li>
          {:else}<li class="dim">No recordings yet. Record the microphone to start.</li>{/each}
        </ul>
      </section>
      <section class="panel" aria-labelledby="projs">
        <header><h2 id="projs">Projects</h2><span class="grow"></span><button class="amp-btn small primary" onclick={newProject}>New project</button></header>
        <ul class="list">
          {#each projects as p (p)}
            <li class:on={project?.project === p}><button class="open" onclick={() => open(p)}>{nameOf(p, 'Project')}</button></li>
          {:else}<li class="dim">No projects yet.</li>{/each}
        </ul>
      </section>
      <!-- Installing Bookshelf adds this to Lab (issue 145). -->
      {#if installed.has('bookshelf')}<MakeAudiobook />{/if}
    </aside>

    <section class="panel editor" aria-label="Project editor">
      {#if !project}
        <div class="empty"><b>Open or start a project</b><span>Put recordings on tracks, trim and fade them, then render the mix with effects into a new recording.</span><button class="amp-btn primary" onclick={newProject}>New project</button></div>
      {:else}
        <header>
          <input class="title" value={nameOf(project.project, 'Project')} aria-label="Project name" onchange={e => rename(project!.project, e.currentTarget.value)} />
          <Pill tone={saved ? 'muted' : 'info'}>{saved ? 'Saved' : 'Saving…'}</Pill>
          <span class="grow"></span>
          <span class="dim">Playhead {clock(playhead)}</span>
          <label class="dim">Zoom <input type="range" min="10" max="200" bind:value={zoom} aria-label="Zoom" /></label>
        </header>
        <div class="timeline" role="presentation" bind:this={timeline} onclick={seek}>
          <div class="lanes" style:width="{px(end) + 200}px">
            {#each Array(tracks) as _, t}
              <div class="lane" class:target={addTrack === t}>
                <button class="lane-name" onclick={e => { e.stopPropagation(); addTrack = t }} title="Add recordings to this track">Track {t + 1}</button>
              </div>
            {/each}
            {#each project.clips as c, i (i)}
              <div class="clip" class:sel={selected === i} role="button" tabindex="0" aria-label="{nameOf(c.recording)} on track {c.track + 1} at {clock(c.start)}"
                style:left="{px(c.start) + LANE}px" style:width="{Math.max(8, px(c.frames))}px" style:top="{c.track * 64 + 6}px"
                onpointerdown={e => { e.stopPropagation(); drag(e, i) }} onclick={e => { e.stopPropagation(); seek(e) }}
                onkeydown={e => { if (e.key === 'Delete' || e.key === 'Backspace') { selected = i; removeClip() } }}>
                {#if waves[c.recording]}<Wave peaks={waves[c.recording].peaks} from={c.offset / frames(c.recording)} to={(c.offset + c.frames) / frames(c.recording)} />{/if}
                {#if c.fade_in}<span class="fade in" style:width="{px(c.fade_in)}px"></span>{/if}
                {#if c.fade_out}<span class="fade out" style:width="{px(c.fade_out)}px"></span>{/if}
                <small>{nameOf(c.recording)}</small>
              </div>
            {/each}
            <div class="playhead" style:left="{px(playhead) + LANE}px" aria-hidden="true"></div>
          </div>
        </div>
        <p class="fine">Click the timeline or a clip to move the playhead. Drag clips to move them. Pick a track name, then Add a recording from the list.</p>

        {#if clip}
          {@const max = frames(clip.recording)}
          <div class="inspector" aria-label="Selected clip">
            <b>{nameOf(clip.recording)}</b>
            <div class="grid">
              <label>Track <select value={clip.track} onchange={e => edit({ track: Number(e.currentTarget.value) })}>{#each Array(Math.min(32, tracks + 1)) as _, t}<option value={t}>{t + 1}</option>{/each}</select></label>
              <Fader label="Gain" min={0} max={2} step={0.01} home={1} value={clip.gain} show={v => `${Math.round(v * 100)}%`} oninput={v => edit({ gain: v })} />
              <Fader label="Trim start" min={0} max={Math.max(0, clip.offset + clip.frames - RATE / 10)} step={RATE / 100} value={clip.offset} show={v => clock(v)}
                oninput={v => { const off = Math.round(v); const keepEnd = clip.offset + clip.frames; edit({ offset: off, frames: keepEnd - off, fade_in: Math.min(clip.fade_in, keepEnd - off), fade_out: Math.min(clip.fade_out, keepEnd - off) }) }} />
              <Fader label="Length" min={RATE / 10} max={Math.max(RATE / 10, max - clip.offset)} step={RATE / 100} value={clip.frames} show={v => clock(v)}
                oninput={v => { const f = Math.round(v); edit({ frames: f, fade_in: Math.min(clip.fade_in, f), fade_out: Math.min(clip.fade_out, f) }) }} />
              <Fader label="Fade in" min={0} max={clip.frames} step={RATE / 100} value={clip.fade_in} show={v => clock(v)} oninput={v => edit({ fade_in: Math.round(v) })} />
              <Fader label="Fade out" min={0} max={clip.frames} step={RATE / 100} value={clip.fade_out} show={v => clock(v)} oninput={v => edit({ fade_out: Math.round(v) })} />
            </div>
            <div class="row">
              <button class="amp-btn small" onclick={() => listen(clip.recording, clip.offset)}>{playing?.id === clip.recording ? 'Stop' : 'Play clip'}</button>
              <button class="amp-btn small" onclick={split}>Split at playhead</button>
              <button class="amp-btn small ghost danger" onclick={removeClip}>Remove clip</button>
            </div>
          </div>
        {/if}

        <details class="fx" open>
          <summary>Render the mix with effects</summary>
          <div class="grid">
            <Fader label="Low" min={-24} max={12} step={0.5} home={0} value={fx.low} show={v => `${v} dB`} oninput={v => (fx.low = v)} />
            <Fader label="Mid" min={-24} max={12} step={0.5} home={0} value={fx.mid} show={v => `${v} dB`} oninput={v => (fx.mid = v)} />
            <Fader label="High" min={-24} max={12} step={0.5} home={0} value={fx.high} show={v => `${v} dB`} oninput={v => (fx.high = v)} />
            <Fader label="Filter" min={-1} max={1} step={0.01} home={0} value={fx.filter} show={v => Math.abs(v) < 0.02 ? 'Off' : v < 0 ? 'Low-pass' : 'High-pass'} oninput={v => (fx.filter = Math.abs(v) < 0.03 ? 0 : v)} />
            <Fader label="Vocals" min={-1} max={1} step={0.01} home={0} value={fx.vocals} show={v => v.toFixed(2)} oninput={v => (fx.vocals = v)} />
            <Fader label="Drums" min={-1} max={1} step={0.01} home={0} value={fx.drums} show={v => v.toFixed(2)} oninput={v => (fx.drums = v)} />
            <Fader label="Bass" min={-1} max={1} step={0.01} home={0} value={fx.bass} show={v => v.toFixed(2)} oninput={v => (fx.bass = v)} />
          </div>
          <div class="effects">
            <div class="effect"><Toggle on={echo.on} label="Echo" onchange={v => (echo.on = v)} /><b>Echo</b>
              {#if echo.on}<Fader label="Delay" min={1} max={2000} step={1} value={echo.delay_ms} show={v => `${v} ms`} oninput={v => (echo.delay_ms = Math.round(v))} />
              <Fader label="Decay" min={0} max={1} step={0.01} value={echo.decay} show={v => v.toFixed(2)} oninput={v => (echo.decay = v)} />
              <Fader label="Repeats" min={1} max={8} step={1} value={echo.repeats} show={v => `${v}`} oninput={v => (echo.repeats = Math.round(v))} />{/if}</div>
            <div class="effect"><Toggle on={reverb.on} label="Reverb" onchange={v => (reverb.on = v)} /><b>Reverb</b>
              {#if reverb.on}<Fader label="Room" min={100} max={5000} step={10} value={reverb.decay_ms} show={v => `${(v / 1000).toFixed(1)} s`} oninput={v => (reverb.decay_ms = Math.round(v))} />
              <Fader label="Mix" min={0} max={1} step={0.01} value={reverb.mix} show={v => `${Math.round(v * 100)}%`} oninput={v => (reverb.mix = v)} />{/if}</div>
            <div class="effect"><Toggle on={robot.on} label="Robot" onchange={v => (robot.on = v)} /><b>Robot</b>
              {#if robot.on}<Fader label="Pitch" min={20} max={2000} step={1} value={robot.hz} show={v => `${v} Hz`} oninput={v => (robot.hz = Math.round(v))} />
              <Fader label="Mix" min={0} max={1} step={0.01} value={robot.mix} show={v => `${Math.round(v * 100)}%`} oninput={v => (robot.mix = v)} />{/if}</div>
            <div class="effect"><Toggle on={lofi.on} label="Lo-fi" onchange={v => (lofi.on = v)} /><b>Lo-fi</b>
              {#if lofi.on}<Fader label="Bits" min={2} max={16} step={1} value={lofi.bits} show={v => `${v}`} oninput={v => (lofi.bits = Math.round(v))} />
              <Fader label="Crunch" min={1} max={48} step={1} value={lofi.hold_frames} show={v => `${v}`} oninput={v => (lofi.hold_frames = Math.round(v))} />{/if}</div>
            <div class="effect"><Toggle on={tune.on} label="Auto-tune" onchange={v => (tune.on = v)} /><b>Auto-tune</b>
              {#if tune.on}<label class="dim">Key <select bind:value={tune.key}>{#each KEYS as k}<option value={k}>{k || 'Detect'}</option>{/each}</select></label>
              <Fader label="Strength" min={0} max={1} step={0.01} value={tune.strength} show={v => `${Math.round(v * 100)}%`} oninput={v => (tune.strength = v)} />{/if}</div>
          </div>
          <button class="amp-btn primary" disabled={rendering} onclick={render}>{rendering ? 'Rendering…' : 'Render to a new recording'}</button>
        </details>
      {/if}
    </section>
  </div>
  {/if}
</div>

<style>
  .lab { flex: 1 1 100%; box-sizing: border-box; display: flex; flex-direction: column; gap: 14px; padding: 20px 24px 32px; min-width: 0; }
  @media (max-width: 720px) { .lab { padding: 12px 12px 24px; } }
  .cols { display: grid; grid-template-columns: minmax(260px, 340px) minmax(0, 1fr); gap: 14px; align-items: start; }
  @media (max-width: 980px) { .cols { grid-template-columns: 1fr; } }
  .side { display: flex; flex-direction: column; gap: 14px; min-width: 0; }
  .panel { display: flex; flex-direction: column; gap: 10px; padding: 14px; border-radius: var(--amp-radius-lg); background: var(--amp-panel); border: 1px solid var(--amp-line); min-width: 0; }
  header { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  h2 { margin: 0; font-size: 15px; }
  .grow { flex: 1; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; }
  .rec { border-color: var(--amp-danger); color: var(--amp-danger-soft); }
  .dot { display: inline-block; width: 8px; height: 8px; margin-right: 6px; border-radius: 50%; background: var(--amp-danger); animation: blink 1s infinite; }
  @keyframes blink { 50% { opacity: .3 } }
  .meter { height: 6px; border-radius: 3px; background: var(--amp-raised); overflow: hidden; }
  .meter span { display: block; height: 100%; background: var(--amp-accent); }
  .list { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
  .list li { display: flex; flex-direction: column; gap: 4px; padding: 8px; border-radius: var(--amp-radius-sm); background: var(--amp-bg); }
  .list li.on { outline: 1px solid var(--amp-accent); }
  .wave { height: 28px; color: var(--amp-accent); opacity: .8; }
  .meta { display: flex; gap: 8px; align-items: center; font-size: 12px; color: var(--amp-text-dim); }
  .name, .title { flex: 1; min-width: 0; font: inherit; font-weight: 600; color: var(--amp-text); background: transparent; border: 1px solid transparent; border-radius: 4px; padding: 2px 4px; }
  .name { font-size: 13px; }
  .title { font-size: 16px; flex: 0 1 280px; }
  .name:hover, .name:focus, .title:hover, .title:focus { border-color: var(--amp-border); outline: none; }
  .acts { display: flex; gap: 6px; flex-wrap: wrap; }
  .open { all: unset; cursor: pointer; font-size: 14px; font-weight: 600; }
  .ghost { background: transparent; }
  .danger { color: var(--amp-danger-soft); }
  .editor { min-height: 420px; }
  .empty { display: flex; flex-direction: column; align-items: flex-start; gap: 8px; padding: 40px 10px; }
  .empty span { color: var(--amp-text-soft); font-size: 13px; max-width: 520px; }
  .timeline { position: relative; overflow-x: auto; border-radius: var(--amp-radius); background: var(--amp-bg-deep, var(--amp-bg)); cursor: text; }
  .lanes { position: relative; min-width: 100%; }
  .lane { height: 64px; border-bottom: 1px solid var(--amp-line); display: flex; align-items: center; }
  .lane.target { background: color-mix(in srgb, var(--amp-accent) 8%, transparent); }
  .lane-name { position: sticky; left: 0; z-index: 2; width: 84px; height: 100%; border: 0; border-right: 1px solid var(--amp-line); background: var(--amp-panel); color: var(--amp-text-soft); font: inherit; font-size: 12px; cursor: pointer; }
  .lane.target .lane-name { color: var(--amp-accent); font-weight: 700; }
  .clip { position: absolute; height: 52px; border-radius: 6px; background: color-mix(in srgb, var(--amp-accent) 30%, var(--amp-panel)); border: 1px solid var(--amp-accent); color: var(--amp-accent); overflow: hidden; cursor: grab; touch-action: none; }
  .clip.sel { outline: 2px solid var(--amp-text); }
  .clip small { position: absolute; left: 6px; top: 3px; font-size: 11px; color: var(--amp-text); text-shadow: 0 1px 2px rgb(0 0 0 / .6); pointer-events: none; }
  .fade { position: absolute; top: 0; bottom: 0; pointer-events: none; }
  .fade.in { left: 0; background: linear-gradient(to right, rgb(0 0 0 / .45), transparent); }
  .fade.out { right: 0; background: linear-gradient(to left, rgb(0 0 0 / .45), transparent); }
  .playhead { position: absolute; top: 0; bottom: 0; width: 2px; background: var(--amp-danger); pointer-events: none; z-index: 3; }
  .inspector { display: flex; flex-direction: column; gap: 10px; padding: 12px; border-radius: var(--amp-radius); background: var(--amp-bg); }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(200px, 1fr)); gap: 10px 16px; align-items: center; }
  .grid label, .effect label { display: flex; align-items: center; gap: 8px; font-size: 12px; color: var(--amp-text-dim); }
  select { font: inherit; font-size: 13px; padding: 5px 8px; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-field); color: var(--amp-text); }
  .fx { display: flex; flex-direction: column; gap: 12px; }
  .fx summary { cursor: pointer; font-weight: 700; font-size: 14px; margin-bottom: 10px; }
  .effects { display: flex; flex-direction: column; gap: 8px; margin: 12px 0; }
  .effect { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; padding: 8px 10px; border-radius: var(--amp-radius-sm); background: var(--amp-bg); }
  .effect b { width: 80px; font-size: 13px; }
  .effect :global(.fader) { flex: 1 1 160px; }
  .note { margin: 0; padding: 10px 12px; border-radius: var(--amp-radius); background: color-mix(in srgb, var(--amp-info) 14%, transparent); font-size: 13px; }
  .dim { margin: 0; color: var(--amp-text-dim); font-size: 12px; }
  .fine { margin: 0; font-size: 12px; color: var(--amp-text-dim); }
  .link { background: none; border: 0; padding: 0; font: inherit; color: var(--amp-accent); text-decoration: underline; cursor: pointer; }
</style>
