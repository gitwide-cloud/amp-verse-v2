<script lang="ts">
  // Lab, laid out like the "Lab" mockup: the project's name and a row of tools on top; tracks with
  // coloured clips and a playhead; the whole mix with IN/OUT, transport and fades underneath; the
  // selected clip and the effects on the right; your recordings to drag in at the bottom.
  import { onMount } from 'svelte'
  import { Dialog, MenuButton, SearchField, type MenuItem } from '@amp/kit'
  import type { Clip, Project, Render, Timeline } from '@amp/api/lab'
  import { songInfos, type SongInfo } from '../lib/songs'
  import type { SongRow } from '@amp/api/library'
  import Fader from '../components/dj/Fader.svelte'
  import Toggle from '../components/Toggle.svelte'
  import Wave from '../components/lab/Wave.svelte'
  import MakeAudiobook from '../components/lab/MakeAudiobook.svelte'
  import { installed } from '../lib/modules.svelte'
  import { call, EngineError } from '../lib/engine'
  import { RATE, clock, play, playMix, recordMic, saveWav } from '../lib/lab'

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
  let snap = $state(0.1) // seconds; 0 = off
  let extraTracks = $state(0)
  let inAt = $state<number | null>(null)
  let outAt = $state<number | null>(null)
  let loop = $state(false)
  let onlySelection = $state(false)
  let picking = $state(false)

  const nameOf = (id: string, kind = 'Recording') => names[id] ?? `${kind} ${id.slice(0, 4)}`
  const frames = (id: string) => waves[id]?.frames ?? 0
  // Each track has its own colour, from the skin.
  const TONES = ['var(--amp-deck-a)', 'var(--amp-accent-cyan)', 'var(--amp-accent-violet)', 'var(--amp-ok)', 'var(--amp-info)', 'var(--amp-warn)']
  const tone = (t: number) => TONES[t % TONES.length]

  async function load() {
    try {
      ;[recordings, projects] = await Promise.all([call<string[]>('lab', 'recordings'), call<string[]>('lab', 'projects')])
      phase = 'ready'
      for (const r of recordings) if (!waves[r]) wave(r)
    } catch { phase = 'error' }
  }
  async function wave(id: string) { try { waves[id] = await call<Timeline>('lab', 'timeline', { recording: id }) } catch { /* shown without a waveform */ } }
  onMount(() => { load(); const t = setInterval(() => (now = Date.now()), 250); return () => { clearInterval(t); playing?.stop(); recording?.stop() } })

  let noteTimer: ReturnType<typeof setTimeout> | undefined
  function say(t: string) { note = t; clearTimeout(noteTimer); noteTimer = setTimeout(() => (note = ''), 8000) }

  // Recordings
  async function toggleMic() {
    if (recording) {
      const r = recording; recording = null; level = 0
      try {
        const id = await r.stop(); rename(id, `Microphone ${new Date().toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })}`); await load()
        if (project) { await wave(id); addClip(id, nextTrack()) }
      } catch { say('The recording couldn\'t be saved.') }
      return
    }
    try { recording = { stop: await recordMic(v => (level = Math.max(v, level * 0.85))), since: Date.now() } }
    catch (e) { say(/denied|permission|NotAllowed/i.test(String(e)) ? 'AMP Verse isn\'t allowed to use the microphone. Allow it in your browser or system settings.' : 'Couldn\'t start recording. Is a microphone connected?') }
  }
  async function importSong(row: Pick<SongRow, 'id' | 'title' | 'artist'>) {
    picking = false
    try {
      const r = await call<{ recording: string }>('lab', 'import_song', { song: row.id })
      rename(r.recording, `${row.title}${row.artist ? ` · ${row.artist}` : ''}`)
      await load()
      // Issue 237: on Android an import could vanish. Say so instead of showing it and losing it.
      if (!recordings.includes(r.recording)) { say(`“${row.title}” didn't save in Lab. Try again; if it keeps happening, it's being fixed.`); return }
      await wave(r.recording)
      if (project) addClip(r.recording, nextTrack())
      say(`“${row.title}” is in Lab.`)
    } catch (e) {
      say(e instanceof EngineError && e.code === 'not_implemented' ? 'Bringing a library song into Lab comes with the next Lab update.'
        : row.id.startsWith('server:') ? `“${row.title}” is on your server. Keep it on this device first (song menu › Keep on this device), then add it to Lab.`
        : `Couldn't bring “${row.title}” into Lab${(e as Error).message ? `: ${(e as Error).message}` : '.'}`)
    }
  }
  function listen(id: string, from = 0) {
    if (playing) { const same = playing.id === id; playing.stop(); playing = null; if (same) return }
    playing = { id, stop: play(id, from, undefined, () => (playing = null)) }
  }
  async function exportWav(id: string) {
    try { await saveWav(id, nameOf(id).replace(/[^\p{L}\p{N} _.-]/gu, '')) } catch { say('Couldn\'t save that recording as a WAV file.') }
  }

  // Projects
  async function newProject() {
    try { project = await call<Project>('lab', 'project_create'); rename(project.project, `Project ${projects.length + 1}`); reset(); await load() }
    catch { say('Couldn\'t create a project.') }
  }
  async function open(id: string) {
    try { project = await call<Project>('lab', 'project_get', { project: id }); reset() } catch { say('Couldn\'t open that project.') }
  }
  function reset() { selected = null; playhead = 0; inAt = outAt = null; history = []; extraTracks = 0 }
  const projectMenu = (): MenuItem[] => [
    { label: 'New project', onselect: newProject },
    {
      label: 'Open project', disabled: !projects.length,
      children: projects.map(p => ({
        label: nameOf(p, 'Project'), hint: project?.project === p ? 'Open' : undefined, onselect: () => open(p),
      })),
    },
  ]

  // Edits: each change is saved shortly after, and can be undone.
  let history: Clip[][] = $state([])
  let saveTimer: ReturnType<typeof setTimeout> | undefined
  let saved = $state(true)
  function change(clips: Clip[], undoable = true) {
    if (!project) return
    if (undoable) history = [...history.slice(-49), $state.snapshot(project.clips) as Clip[]]
    project = { ...project, clips }
    saved = false
    clearTimeout(saveTimer)
    const snapshot = $state.snapshot(project) as Project
    saveTimer = setTimeout(async () => {
      try { await call('lab', 'project_save', snapshot); saved = true }
      catch { say('That change isn\'t allowed (a clip can\'t run past its recording, or fades are longer than the clip). It wasn\'t saved.') }
    }, 400)
  }
  function undo() {
    const last = history.at(-1)
    if (!last || !project) return
    history = history.slice(0, -1)
    change(last, false)
    if (selected != null && selected >= last.length) selected = null
  }
  const used = $derived(project ? Math.max(0, ...project.clips.map(c => c.track + 1)) : 0)
  const tracks = $derived(Math.max(3, used + extraTracks))
  const nextTrack = () => (project && selected != null ? project.clips[selected].track : used)
  const end = $derived(project ? Math.max(RATE * 30, ...project.clips.map(c => c.start + c.frames)) : RATE * 30)
  const length = $derived(project?.clips.length ? Math.max(...project.clips.map(c => c.start + c.frames)) : 0)
  const px = (f: number) => (f / RATE) * zoom
  const LANE = 170 // track headers, in pixels
  const snapTo = (f: number) => snap ? Math.round(f / (snap * RATE)) * snap * RATE : Math.round(f)

  function addClip(id: string, track = nextTrack()) {
    if (!project) return
    const total = frames(id)
    if (!total) { say('That recording is still loading. Try again in a moment.'); return }
    const start = Math.max(0, ...project.clips.filter(c => c.track === track).map(c => c.start + c.frames))
    change([...project.clips, { recording: id, track, start, offset: 0, frames: total, gain: 1, fade_in: 0, fade_out: 0 }])
    selected = project.clips.length - 1
  }
  function edit(patch: Partial<Clip>, i = selected) {
    if (!project || i == null) return
    change(project.clips.map((c, j) => j === i ? { ...c, ...patch } : c))
  }
  function removeClip() {
    if (!project || selected == null) return
    change(project.clips.filter((_, i) => i !== selected)); selected = null
  }
  async function split() {
    if (!project || selected == null) { say('Pick a clip, put the playhead inside it, then Split.'); return }
    await call('lab', 'project_save', $state.snapshot(project)).catch(() => {})
    history = [...history.slice(-49), $state.snapshot(project.clips) as Clip[]]
    try { project = await call<Project>('lab', 'project_split', { project: project.project, index: selected, frame: Math.round(playhead) }); saved = true }
    catch { history = history.slice(0, -1); say('Put the playhead inside the selected clip, away from its fades, to split it.') }
  }
  // Trim: keep only the part of the selected clip between IN and OUT.
  function trim() {
    if (!clip || selected == null) { say('Pick a clip first.'); return }
    if (inAt == null || outAt == null) { say('Set IN and OUT under the whole mix, then Trim keeps only that part of the clip.'); return }
    const a = Math.max(inAt, clip.start), b = Math.min(outAt, clip.start + clip.frames)
    if (b - a < RATE / 10) { say('IN and OUT don\'t cover the selected clip.'); return }
    edit({ start: Math.round(a), offset: Math.round(clip.offset + (a - clip.start)), frames: Math.round(b - a), fade_in: 0, fade_out: 0 })
  }
  function fade() {
    if (!clip) { say('Pick a clip first.'); return }
    const f = Math.min(RATE, Math.floor(clip.frames / 2))
    edit({ fade_in: f, fade_out: f })
  }
  // Crossfade: overlap the selected clip with the one before it on its track, fading one into the other.
  function crossfade() {
    if (!project || !clip || selected == null) { say('Pick the second clip of the two to crossfade.'); return }
    const prev = project.clips.map((c, i) => ({ c, i })).filter(({ c, i }) => i !== selected && c.track === clip.track && c.start < clip.start).sort((a, b) => b.c.start - a.c.start)[0]
    if (!prev) { say('Put another clip before this one on the same track to crossfade.'); return }
    const want = Math.min(2 * RATE, Math.floor(prev.c.frames / 2), Math.floor(clip.frames / 2))
    const prevEnd = prev.c.start + prev.c.frames
    const start = Math.max(prev.c.start + 1, Math.min(clip.start, prevEnd - want))
    const overlap = Math.min(want, prevEnd - start)
    change(project.clips.map((c, i) => i === selected ? { ...c, start, fade_in: overlap } : i === prev.i ? { ...c, fade_out: overlap } : c))
  }
  function copy() {
    if (!project || !clip) { say('Pick a clip to copy.'); return }
    change([...project.clips, { ...clip, start: clip.start + clip.frames }])
    selected = project.clips.length - 1
  }
  // Drag a clip sideways to move it (snapped) or up and down to another track.
  function drag(e: PointerEvent, i: number) {
    if (!project) return
    selected = i
    const c = project.clips[i], x0 = e.clientX, y0 = e.clientY, s0 = c.start, t0 = c.track
    const before = $state.snapshot(project.clips) as Clip[]
    const el = e.currentTarget as HTMLElement
    el.setPointerCapture(e.pointerId)
    let moved = false
    const move = (m: PointerEvent) => {
      const start = Math.max(0, snapTo(s0 + ((m.clientX - x0) / zoom) * RATE))
      const track = Math.max(0, Math.min(31, t0 + Math.round((m.clientY - y0) / 88)))
      if (start !== s0 || track !== t0) moved = true
      if (project) project = { ...project, clips: project.clips.map((x, j) => j === i ? { ...x, start, track } : x) }
    }
    const up = () => {
      el.removeEventListener('pointermove', move); el.removeEventListener('pointerup', up)
      if (project && moved) { history = [...history.slice(-49), before]; change(project.clips, false) }
    }
    el.addEventListener('pointermove', move); el.addEventListener('pointerup', up)
  }
  // Trim handles on the selected clip (issue 360): drag an edge; snap follows the Snap setting.
  function trimDrag(e: PointerEvent, i: number, side: 'in' | 'out') {
    if (!project) return
    e.stopPropagation()
    const c = project.clips[i], x0 = e.clientX, max = frames(c.recording)
    const before = $state.snapshot(project.clips) as Clip[]
    const el = e.currentTarget as HTMLElement
    el.setPointerCapture(e.pointerId)
    const move = (m: PointerEvent) => {
      const d = Math.round(((m.clientX - x0) / zoom) * RATE)
      let next: Clip
      if (side === 'in') {
        const shift = Math.max(-c.offset, Math.min(c.frames - RATE / 10, snapTo(c.start + d) - c.start))
        next = { ...c, start: c.start + shift, offset: c.offset + shift, frames: c.frames - shift }
      } else {
        const end = Math.max(c.start + RATE / 10, Math.min(c.start + max - c.offset, snapTo(c.start + c.frames + d)))
        next = { ...c, frames: Math.round(end - c.start) }
      }
      next = { ...next, fade_in: Math.min(next.fade_in, next.frames), fade_out: Math.min(next.fade_out, next.frames) }
      if (project) project = { ...project, clips: project.clips.map((x, j) => j === i ? next : x) }
    }
    const up = () => {
      el.removeEventListener('pointermove', move); el.removeEventListener('pointerup', up)
      if (project) { history = [...history.slice(-49), before]; change(project.clips, false) }
    }
    el.addEventListener('pointermove', move); el.addEventListener('pointerup', up)
  }
  async function saveNow() { if (!project) return; try { await call('lab', 'project_save', $state.snapshot(project)); saved = true; say('Saved.') } catch { say('Couldn\'t save the project.') } }
  async function exportMix() {
    // Render the mix to a recording, then save it as WAV (MP3 and FLAC aren't in Lab yet).
    if (!project) return
    const before = new Set(recordings)
    await render()
    const id = recordings.find(r => !before.has(r))
    if (id) await exportWav(id)
  }
  let timeline: HTMLElement | undefined = $state()
  function seek(e: MouseEvent) {
    if (!timeline) return
    const box = timeline.getBoundingClientRect()
    playhead = Math.max(0, ((e.clientX - box.left + timeline.scrollLeft - LANE) / zoom) * RATE)
  }
  const clip = $derived(project && selected != null ? project.clips[selected] ?? null : null)
  const ruler = $derived.by(() => {
    const step = zoom >= 80 ? 1 : zoom >= 30 ? 5 : 10
    const out: number[] = []
    for (let s = 0; s * RATE <= end; s += step) out.push(s)
    return out
  })

  // The whole mix: one bar per column, coloured by the loudest track there.
  const COLS = 160
  const mix = $derived.by(() => {
    if (!project || !length) return [] as { h: number, t: number }[]
    const cols = Array.from({ length: COLS }, () => ({ sum: 0, max: 0, t: 0 }))
    for (const c of project.clips) {
      const w = waves[c.recording]; if (!w || !w.peaks.length) continue
      for (let k = 0; k < COLS; k++) {
        const at = (k + 0.5) / COLS * length
        if (at < c.start || at >= c.start + c.frames) continue
        const pos = c.offset + (at - c.start)
        const peak = w.peaks[Math.min(w.peaks.length - 1, Math.floor(pos / w.frames * w.peaks.length))] / 32768
        const into = at - c.start, left = c.start + c.frames - at
        const env = Math.min(1, c.fade_in ? into / c.fade_in : 1, c.fade_out ? left / c.fade_out : 1)
        const v = peak * c.gain * env
        cols[k].sum += v
        if (v > cols[k].max) { cols[k].max = v; cols[k].t = c.track }
      }
    }
    const top = Math.max(0.01, ...cols.map(c => c.sum))
    return cols.map(c => ({ h: Math.max(0.03, c.sum / top), t: c.t }))
  })
  const frac = (f: number | null) => f == null || !length ? 0 : Math.min(1, f / length)

  // Transport: play the whole mix from the playhead (or IN), stop at OUT when asked, loop the region.
  function playAll(from = onlySelection && inAt != null ? inAt : playhead) {
    if (!project) return
    if (playing) { playing.stop(); playing = null }
    if (!project.clips.length) { say('Add a recording to the project first.'); return }
    const stopAt = (onlySelection || loop) && outAt != null ? outAt : Infinity
    let stop = () => {}
    stop = playMix(project.project, Math.round(from), undefined, f => {
      playhead = f
      if (f >= stopAt) {
        stop(); playing = null
        if (loop && inAt != null) playAll(inAt)
      }
    }, () => (playing = null))
    playing = { id: 'mix', stop }
  }
  function toggleMix() { if (playing?.id === 'mix') { playing.stop(); playing = null } else playAll() }
  function stopAll() { playing?.stop(); playing = null; playhead = inAt ?? 0 }
  function nudge(seconds: number) { playhead = Math.max(0, Math.min(length, playhead + seconds * RATE)); if (playing?.id === 'mix') playAll(playhead) }
  const FADES: [string, number][] = [['Off', 0], ['½', 0.5], ['1', 1], ['2', 2], ['4', 4]]

  // Effects, rendered over the whole mix into a new recording.
  let fx = $state({ low: 0, mid: 0, high: 0, filter: 0, vocals: 0, drums: 0, bass: 0 })
  let echo = $state({ on: false, delay_ms: 375, decay: 0.4, repeats: 3 })
  let reverb = $state({ on: false, decay_ms: 1500, mix: 0.3 })
  let robot = $state({ on: false, hz: 120, mix: 0.6 })
  let lofi = $state({ on: false, bits: 8, hold_frames: 4 })
  let tune = $state({ on: false, key: '', strength: 0.8 })
  let filterOn = $state(false)
  let more = $state(false)
  async function render(range?: { start_frame: number, end_frame: number }) {
    if (!project) return
    if (!project.clips.length) { say('Add a recording to the project first.'); return }
    rendering = true
    const params: Render = {
      project: project.project,
      fx: { stems: [fx.vocals, fx.drums, fx.bass], eq_db: [fx.low, fx.mid, fx.high], filter: filterOn ? fx.filter || -0.4 : 0 },
      ...(echo.on ? { echo: { delay_ms: echo.delay_ms, decay: echo.decay, repeats: echo.repeats } } : {}),
      ...(reverb.on ? { reverb: { decay_ms: reverb.decay_ms, mix: reverb.mix } } : {}),
      ...(robot.on ? { robot: { hz: robot.hz, mix: robot.mix } } : {}),
      ...(lofi.on ? { lofi: { bits: lofi.bits, hold_frames: lofi.hold_frames } } : {}),
      ...(tune.on ? { auto_tune: { ...(tune.key ? { key: tune.key } : {}), strength: tune.strength } } : {}),
      ...(range ?? {}),
    }
    try {
      // Muted or not-soloed tracks are left out of this render, then the full project is saved back.
      const full = $state.snapshot(project)
      const held = muted.size || soloed.size
      await call('lab', 'project_save', held ? { ...full, clips: full.clips.filter(c => audible(c.track)) } : full)
      const r = await call<{ recording: string } | string>('lab', 'project_render', params).finally(() => { if (held) void call('lab', 'project_save', full).catch(() => {}) })
      const id = typeof r === 'string' ? r : r.recording
      rename(id, `${nameOf(project.project, 'Project')} ${range ? `clip ${clock(range.start_frame)}–${clock(range.end_frame)}` : 'mix'}`)
      await load(); say(`Rendered “${nameOf(id)}”. It's in your recordings.`)
    } catch { say('Couldn\'t render the project. Check the effect settings and try again.') }
    rendering = false
  }
  const KEYS = ['', 'C', 'C#', 'D', 'D#', 'E', 'F', 'F#', 'G', 'G#', 'A', 'A#', 'B', 'Cm', 'C#m', 'Dm', 'D#m', 'Em', 'Fm', 'F#m', 'Gm', 'G#m', 'Am', 'A#m', 'Bm']

  // Track M / S (issue 360 Lab mockup): muted and soloed tracks are left out of the render.
  let muted = $state(new Set<number>())
  let soloed = $state(new Set<number>())
  const toggleSet = (set: Set<number>, t: number) => { const n = new Set(set); if (n.has(t)) n.delete(t); else n.add(t); return n }
  const audible = (t: number) => !muted.has(t) && (!soloed.size || soloed.has(t))
  let playlist = $state<{ name:string, ids:string[] } | null>(null)
  let playlistPage = $state<SongInfo[]>([])
  let offset = $state(0)
  let pageBusy = $state(false)
  async function showPage(start:number) {
    if (!playlist || pageBusy) return
    pageBusy = true
    try {
      playlistPage = await songInfos(playlist.ids.slice(start,start+40))
      offset = start
    } finally { pageBusy = false }
  }
  onMount(() => {
    const id = location.hash.split('/')[2]
    if (!location.hash.startsWith('#/lab/playlist/') || !id) return
    void call<{playlist:{name:string},song_ids:string[]}>('playlists','get',{id:decodeURIComponent(id)})
      .then(list => {
        playlist = { name:list.playlist.name, ids:list.song_ids }
        void showPage(0)
      }).catch(() => say('This playlist could not be opened in Lab.'))
  })
  // Picking a library song to bring in.
  let query = $state('')
  let songs: SongRow[] = $state([])
  $effect(() => {
    if (!picking) return
    const q = query
    const t = setTimeout(() => call<{ songs: SongRow[] }>('library', 'songs', { query: q.trim() || undefined, offset: 0, limit: 40 }).then(p => (songs = p.songs)).catch(() => (songs = [])), 180)
    return () => clearTimeout(t)
  })
  const trackName = (t: number) => names[`${project?.project}:t${t}`] ?? `Track ${t + 1}`
  const trackSource = (t: number) => { const c = project?.clips.find(x => x.track === t); return c ? nameOf(c.recording) : 'Empty · drop a recording here' }
</script>

<div class="lab">
  <header class="head">
    <div class="titles">
      {#if project}
        <div class="tline"><span class="lname">Lab</span><span class="bar">|</span><input class="title" value={nameOf(project.project, 'Project')} aria-label="Project name" onchange={e => rename(project!.project, e.currentTarget.value)} /><span class="pen" aria-hidden="true">✎</span></div>
        <p class="sub">{used} {used === 1 ? 'track' : 'tracks'} · {clock(length).replace(/\.\d$/, '')} · <span class="save" class:ok={saved}>● {saved ? 'Saved' : 'Saving…'}</span></p>
      {:else}
        <h1>Lab</h1>
        <p class="sub">Mashups, clips, samples and your microphone</p>
      {/if}
    </div>
    <div class="hacts">
      <button class="amp-btn rec" class:on={!!recording} onclick={toggleMic} aria-label={recording ? undefined : 'Record microphone'} aria-pressed={!!recording}>
        <span class="dot" class:live={!!recording}></span>{recording ? `Stop · ${clock(((now - recording.since) / 1000) * RATE)}` : 'Record'}
      </button>
      {#if project}
        <button class="amp-btn" aria-pressed={loop} class:onbtn={loop} onclick={() => { loop = !loop; if (loop && (inAt == null || outAt == null)) say('Set IN and OUT under the whole mix to choose the loop.') }}>Loop region</button>
        <label class="amp-btn snap">Snap: <select bind:value={snap} aria-label="Snap">
          <option value={0}>off</option><option value={0.1}>0.1 s</option><option value={0.5}>0.5 s</option><option value={1}>1 s</option></select></label>
      {/if}
      <MenuButton label="Projects" title="Projects" items={projectMenu} />
    </div>
  </header>
  {#if recording}<div class="meter" aria-hidden="true"><span style:width="{Math.min(100, level * 100)}%"></span></div>{/if}

  {#if project}
    <div class="tools" role="toolbar" aria-label="Tools">
      <button class="tool on" aria-pressed="true"><span aria-hidden="true">➤</span> Select</button>
      <button class="tool" aria-label="Split at playhead" onclick={split}><span aria-hidden="true">✂</span> Split</button>
      <button class="tool" onclick={trim} title="Keep only the part between IN and OUT"><span aria-hidden="true">[ ]</span> Trim</button>
      <button class="tool" onclick={fade} title="Fade the selected clip in and out over a second"><span aria-hidden="true">◿</span> Fade</button>
      <button class="tool" onclick={crossfade} title="Overlap the selected clip with the one before it and fade between them"><span aria-hidden="true">✕</span> Crossfade</button>
      <button class="tool" disabled title="Comes with a later Lab update"><span aria-hidden="true">◎</span> Blend 2 songs</button>
      <button class="tool" onclick={copy}><span aria-hidden="true">⧉</span> Copy</button>
      <button class="tool" disabled={!history.length} onclick={undo}><span aria-hidden="true">↶</span> Undo</button>
      <button class="tool add" onclick={() => (picking = true)}>+ Add a song</button>
    </div>
  {/if}

  {#if note}<p class="note" role="status">{note}</p>{/if}

  {#if phase === 'loading'}<p class="dim">Loading Lab…</p>
  {:else if phase === 'error'}<p class="dim">Couldn't reach Lab. <button class="link" onclick={load}>Try again</button></p>
  {:else}
    <div class="cols" class:solo={!project}>
      <div class="left">
        {#if !project}
          <section class="panel empty">
            <b>Open or start a project</b>
            <span>Put recordings and songs on tracks, trim, fade and crossfade them, then render the mix with effects into a new recording.</span>
            <div class="row"><button class="amp-btn primary" onclick={newProject}>New project</button>
              {#if projects.length}<MenuButton label="Open a project" title="Projects" items={projectMenu} />{/if}</div>
          </section>
        {:else}
          <section class="panel tl" aria-label="Tracks">
            <div class="timeline" role="presentation" bind:this={timeline} onclick={seek}>
              <div class="lanes" style:width="{px(end) + LANE + 120}px">
                <div class="ruler" aria-hidden="true">
                  {#each ruler as s}<span style:left="{px(s * RATE) + LANE}px">{`${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`}</span>{/each}
                </div>
                {#each Array(tracks) as _, t}
                  <div class="lane">
                    <div class="lhead" style:--tone={tone(t)}>
                      <div class="trow"><span class="tnum">{t + 1}</span>
                        <input class="tname" value={trackName(t)} aria-label="Track {t + 1} name" title={trackSource(t)} onclick={e => e.stopPropagation()} onchange={e => rename(`${project!.project}:t${t}`, e.currentTarget.value)} /></div>
                      <div class="trow msh" role="group" aria-label="Track {t + 1}">
                        <button class:on={muted.has(t)} aria-pressed={muted.has(t)} aria-label="Mute track {t + 1}" onclick={e => { e.stopPropagation(); muted = toggleSet(muted, t) }}>M</button>
                        <button class:on={soloed.has(t)} aria-pressed={soloed.has(t)} aria-label="Solo track {t + 1}" onclick={e => { e.stopPropagation(); soloed = toggleSet(soloed, t) }}>S</button>
                        <button aria-label="Listen to track {t + 1} on headphones" title="Plays the first clip on this track" onclick={e => { e.stopPropagation(); const c = project?.clips.find(x => x.track === t); if (c) listen(c.recording, c.offset) }}>🎧</button>
                      </div>
                      <span class="tmeter" aria-hidden="true" style:--lv="{playing?.id === 'mix' && audible(t) ? 70 : 0}%"></span>
                    </div>
                  </div>
                {/each}
                {#each project.clips as c, i (i)}
                  <div class="clip" class:sel={selected === i} role="button" tabindex="0" aria-label="{nameOf(c.recording)} on track {c.track + 1} at {clock(c.start)}"
                    style:--tone={tone(c.track)} style:left="{px(c.start) + LANE}px" style:width="{Math.max(10, px(c.frames))}px" style:top="{c.track * 88 + 30}px"
                    onpointerdown={e => { e.stopPropagation(); drag(e, i) }} onclick={e => { e.stopPropagation(); seek(e) }}
                    onkeydown={e => { if (e.key === 'Delete' || e.key === 'Backspace') { selected = i; removeClip() } }}>
                    <small>{nameOf(c.recording)}</small>
                    <div class="cw">{#if waves[c.recording]}<Wave peaks={waves[c.recording].peaks} from={c.offset / frames(c.recording)} to={(c.offset + c.frames) / frames(c.recording)} />{/if}</div>
                    {#if selected === i}<span class="hdl l" role="slider" tabindex="-1" aria-label="Trim the start of {nameOf(c.recording)}" aria-valuenow={c.offset} onpointerdown={e => trimDrag(e, i, 'in')}></span><span class="hdl r" role="slider" tabindex="-1" aria-label="Trim the end of {nameOf(c.recording)}" aria-valuenow={c.frames} onpointerdown={e => trimDrag(e, i, 'out')}></span>{/if}
                    {#if c.fade_in}<span class="fade in" style:width="{px(c.fade_in)}px"></span>{/if}
                    {#if c.fade_out}<span class="fade out" style:width="{px(c.fade_out)}px"></span>{/if}
                  </div>
                {/each}
                <div class="playhead" style:left="{px(playhead) + LANE}px" aria-hidden="true"></div>
              </div>
            </div>
            <div class="tlfoot">
              <button class="amp-btn small" onclick={() => (extraTracks += 1)}>+ Track</button>
              <button class="amp-btn small" onclick={toggleMic}>{recording ? 'Stop mic' : '+ Record mic'}</button>
              <label class="zoom">Zoom <input type="range" min="10" max="200" bind:value={zoom} aria-label="Zoom" /></label>
              <span class="hint">Drag clips to move them, up or down to change track. Click to move the playhead.</span>
            </div>
          </section>

          <section class="panel whole" aria-label="Whole mix">
            <div class="whead"><b class="wtitle">Whole mix</b>
              <span class="grow"></span>{#if inAt != null && outAt != null}<span class="meta">Selection: {clock(inAt)}–{clock(outAt)}</span>{/if}</div>
            <div class="mixwave" role="presentation" onclick={e => { const b = (e.currentTarget as HTMLElement).getBoundingClientRect(); playhead = ((e.clientX - b.left) / b.width) * length }}>
              {#each mix as m}<span style:height="{m.h * 100}%" style:background={tone(m.t)}></span>{/each}
              {#if inAt != null}<i class="mark in" style:left="{frac(inAt) * 100}%">IN</i>{/if}
              {#if outAt != null}<i class="mark out" style:left="{frac(outAt) * 100}%">OUT</i>{/if}
              {#if inAt != null && outAt != null}<i class="sel" style:left="{frac(inAt) * 100}%" style:width="{(frac(outAt) - frac(inAt)) * 100}%"></i>{/if}
              <i class="head" style:left="{frac(playhead) * 100}%"></i>
            </div>
            <div class="transport">
              <button class="tbtn" aria-label="Back to the start" onclick={() => { playhead = 0; if (playing?.id === 'mix') playAll(0) }}>⏮</button>
              <button class="tbtn" aria-label="Back 5 seconds" onclick={() => nudge(-5)}>−5</button>
              <button class="tplay" aria-label={playing?.id === 'mix' ? 'Pause the mix' : 'Play the mix'} onclick={toggleMix}>{playing?.id === 'mix' ? '❚❚' : '▶'}</button>
              <button class="tbtn" aria-label="Forward 5 seconds" onclick={() => nudge(5)}>+5</button>
              <button class="tbtn" aria-label="Stop" onclick={stopAll}>■</button>
              <span class="time"><b>{clock(playhead)}</b> / {clock(length)}</span>
              <span class="grow"></span>
              {#if inAt != null && outAt != null}<button class="amp-btn small" aria-pressed={onlySelection} class:onbtn={onlySelection} onclick={() => (onlySelection = !onlySelection)}>Selection only</button>{/if}
              <button class="amp-btn small" onclick={() => { inAt = Math.round(playhead); if (outAt != null && outAt <= inAt) outAt = null }}>[ Set IN</button>
              <button class="amp-btn small" onclick={() => { outAt = Math.round(playhead); if (inAt != null && inAt >= outAt) inAt = null }}>] Set OUT</button>
              <button class="amp-btn small" disabled={inAt == null && outAt == null} onclick={() => (inAt = outAt = null)}>✕ Clear</button>
            </div>
            <div class="fades" hidden={!clip}>
              <span class="meta">Fade in</span>
              {#each FADES as [l, s]}<button class="chip" class:on={clip && Math.abs(clip.fade_in - s * RATE) < 10} disabled={!clip} onclick={() => edit({ fade_in: Math.min(clip!.frames, Math.round(s * RATE)) })}>{l}{s ? ' s' : ''}</button>{/each}
              <span class="meta">Fade out</span>
              {#each FADES as [l, s]}<button class="chip" class:on={clip && Math.abs(clip.fade_out - s * RATE) < 10} disabled={!clip} onclick={() => edit({ fade_out: Math.min(clip!.frames, Math.round(s * RATE)) })}>{l}{s ? ' s' : ''}</button>{/each}
            </div>
            <div class="bigs">
              <button class="amp-btn" onclick={saveNow}>Save</button>
              <button class="amp-btn" disabled={rendering} onclick={exportMix} title="Renders the whole mix and saves it as a WAV file (MP3 and FLAC come later)">Export ▾</button>
              <button class="amp-btn primary" disabled={rendering || inAt == null || outAt == null} title={inAt == null || outAt == null ? 'Set IN and OUT first' : 'Saves the IN–OUT part as a new recording'}
                onclick={() => render({ start_frame: Math.round(inAt!), end_frame: Math.round(outAt!) })}>✂ Clip IN–OUT</button>
            </div>
          </section>
        {/if}

        <section class="panel bin" aria-labelledby="recs">
          <div class="whead"><h2 id="recs">Your recordings</h2><span class="grow"></span>
            <button class="amp-btn small" onclick={() => (picking = true)}>Add a song</button></div>
          <ul class="list">
            {#each recordings as r (r)}
              <li class:on={playing?.id === r}>
                <div class="wave">{#if waves[r]}<Wave peaks={waves[r].peaks} />{/if}</div>
                <div class="rmeta"><input class="name" value={nameOf(r)} aria-label="Recording name" onchange={e => rename(r, e.currentTarget.value)} /><span>{waves[r] ? clock(waves[r].frames) : '…'}</span></div>
                <div class="acts">
                  <button class="amp-btn small" onclick={() => listen(r)}>{playing?.id === r ? 'Stop' : 'Play'}</button>
                  {#if project}<button class="amp-btn small" onclick={() => addClip(r)} title="Add to {clip ? `track ${clip.track + 1}` : 'a new track'}">Add</button>{/if}
                  <button class="amp-btn small ghost" onclick={() => exportWav(r)}>Save WAV</button>
                </div>
              </li>
            {:else}<li class="dim">No recordings yet. Press Record, or Add a song from your library.</li>{/each}
          </ul>
        </section>
        <!-- Installing Bookshelf adds this to Lab (issue 145). -->
        {#if installed.has('bookshelf')}<MakeAudiobook />{/if}
      </div>

      {#if project}
        <aside class="right">
          <section class="panel" aria-label="Selected clip">
            <span class="amp-label">Selected clip</span>
            {#if clip}
              {@const max = frames(clip.recording)}
              <h2>{nameOf(clip.recording)}</h2>
              <span class="meta">Track {clip.track + 1} · starts {clock(clip.start)} · {clock(clip.frames)} long</span>
              <div class="stack">
                <Fader label="Gain" min={0} max={2} step={0.01} home={1} value={clip.gain} show={v => `${Math.round(v * 100)}%`} oninput={v => edit({ gain: v })} />
                <Fader label="Trim start" min={0} max={Math.max(0, clip.offset + clip.frames - RATE / 10)} step={RATE / 100} value={clip.offset} show={v => clock(v)}
                  oninput={v => { const off = Math.round(v); const keepEnd = clip.offset + clip.frames; edit({ offset: off, frames: keepEnd - off, fade_in: Math.min(clip.fade_in, keepEnd - off), fade_out: Math.min(clip.fade_out, keepEnd - off) }) }} />
                <Fader label="Length" min={RATE / 10} max={Math.max(RATE / 10, max - clip.offset)} step={RATE / 100} value={clip.frames} show={v => clock(v)}
                  oninput={v => { const f = Math.round(v); edit({ frames: f, fade_in: Math.min(clip.fade_in, f), fade_out: Math.min(clip.fade_out, f) }) }} />
              </div>
              <div class="pair">
                <button class="amp-btn small" onclick={() => listen(clip.recording, clip.offset)}>{playing?.id === clip.recording ? 'Stop' : 'Play clip'}</button>
                <button class="amp-btn small danger" onclick={removeClip}>Remove clip</button>
              </div>
              <p class="fine">Stems (vocals, drums, bass, melody) for a song clip come with a later Lab update.</p>
            {:else}<p class="dim">Pick a clip on a track to trim, fade or change its volume.</p>{/if}
          </section>

          <section class="panel" aria-labelledby="fxh">
            <div class="whead"><span class="amp-label" id="fxh">Effects on the mix</span></div>
            <div class="fxrow"><Toggle on={tune.on} label="Auto-Tune" onchange={v => (tune.on = v)} /><div class="fxt"><b>Auto-Tune</b><span>Key {tune.key || 'detected'} · the robot-pop sound</span></div>
              <input type="range" min="0" max="1" step="0.01" bind:value={tune.strength} aria-label="Auto-Tune strength" /></div>
            {#if tune.on}<label class="sub2">Key <select bind:value={tune.key}>{#each KEYS as k}<option value={k}>{k || 'Detect'}</option>{/each}</select></label>{/if}
            <div class="fxrow"><Toggle on={filterOn} label="Filter" onchange={v => (filterOn = v)} /><div class="fxt"><b>Filter</b><span>{fx.filter < 0 ? 'Low-pass' : fx.filter > 0 ? 'High-pass' : 'Low-pass'}</span></div>
              <input type="range" min="-1" max="1" step="0.01" bind:value={fx.filter} aria-label="Filter: left low-pass, right high-pass" /></div>
            <div class="fxrow"><Toggle on={echo.on} label="Echo" onchange={v => (echo.on = v)} /><div class="fxt"><b>Echo</b><span>{echo.delay_ms} ms · {Math.round(echo.decay * 100)}% feedback</span></div>
              <input type="range" min="0" max="0.95" step="0.01" bind:value={echo.decay} aria-label="Echo feedback" /></div>
            {#if echo.on}<div class="sub2"><Fader label="Delay" min={1} max={2000} step={1} value={echo.delay_ms} show={v => `${v} ms`} oninput={v => (echo.delay_ms = Math.round(v))} />
              <Fader label="Repeats" min={1} max={8} step={1} value={echo.repeats} show={v => `${v}`} oninput={v => (echo.repeats = Math.round(v))} /></div>{/if}
            <div class="fxrow"><Toggle on={reverb.on} label="Reverb" onchange={v => (reverb.on = v)} /><div class="fxt"><b>Reverb</b><span>{(reverb.decay_ms / 1000).toFixed(1)} s room</span></div>
              <input type="range" min="0" max="1" step="0.01" bind:value={reverb.mix} aria-label="Reverb mix" /></div>
            <div class="fxrow"><Toggle on={robot.on} label="Robot" onchange={v => (robot.on = v)} /><div class="fxt"><b>Robot</b><span>Vocoder voice</span></div>
              <input type="range" min="0" max="1" step="0.01" bind:value={robot.mix} aria-label="Robot mix" /></div>
            <div class="fxrow"><Toggle on={lofi.on} label="Lo-fi" onchange={v => (lofi.on = v)} /><div class="fxt"><b>Lo-fi</b><span>Bit crush · {lofi.bits} bits</span></div>
              <input type="range" min="2" max="16" step="1" bind:value={lofi.bits} aria-label="Lo-fi bits" /></div>
            <button class="drop" aria-expanded={more} onclick={() => (more = !more)}><span>EQ</span><span aria-hidden="true">▾</span></button>
            <button class="drop" aria-expanded={more} onclick={() => (more = !more)}><span>Stems (vocals · drums · bass · other)</span><span aria-hidden="true">▾</span></button>
            {#if more}
              <div class="sub2">
                <Fader label="Low" min={-24} max={12} step={0.5} home={0} value={fx.low} show={v => `${v} dB`} oninput={v => (fx.low = v)} />
                <Fader label="Mid" min={-24} max={12} step={0.5} home={0} value={fx.mid} show={v => `${v} dB`} oninput={v => (fx.mid = v)} />
                <Fader label="High" min={-24} max={12} step={0.5} home={0} value={fx.high} show={v => `${v} dB`} oninput={v => (fx.high = v)} />
                <Fader label="Vocals" min={-1} max={1} step={0.01} home={0} value={fx.vocals} show={v => v.toFixed(2)} oninput={v => (fx.vocals = v)} />
                <Fader label="Drums" min={-1} max={1} step={0.01} home={0} value={fx.drums} show={v => v.toFixed(2)} oninput={v => (fx.drums = v)} />
                <Fader label="Bass" min={-1} max={1} step={0.01} home={0} value={fx.bass} show={v => v.toFixed(2)} oninput={v => (fx.bass = v)} />
              </div>
            {/if}
            <button class="amp-btn primary" disabled={rendering} onclick={() => render()}>{rendering ? 'Rendering…' : 'Render to a new recording'}</button>
            <p class="fine">Effects apply to the whole mix when you render. Your clips aren't changed.</p>
          </section>
        </aside>
      {/if}
    </div>
  {/if}
</div>

{#if playlist}
  <Dialog open={true} title={playlist.name} onclose={() => (playlist = null)} width={560}>
    <p>{playlist.ids.length} songs · Choose tracks to edit in Lab.</p>
    <ul class="pick">
      {#each playlistPage as row, i (offset+i)}
        <li><div class="txt"><b>{row.title}</b><span>{row.artist}</span></div>
          <button class="amp-btn small" disabled={row.missing || pageBusy} onclick={async () => {
            pageBusy = true
            try { await importSong(row) } finally { pageBusy = false }
          }}>Add</button>
        </li>
      {/each}
    </ul>
    {#snippet actions()}
      <button class="amp-btn" disabled={pageBusy || !offset} onclick={() => showPage(offset-40)}>Previous</button>
      <button class="amp-btn" disabled={pageBusy || offset+40 >= (playlist?.ids.length ?? 0)} onclick={() => showPage(offset+40)}>Next</button>
      <button class="amp-btn primary" onclick={() => (playlist = null)}>Done</button>
    {/snippet}
  </Dialog>
{/if}

<Dialog open={picking} title="Add a song from your library" onclose={() => (picking = false)} width={560}>
  <SearchField bind:value={query} placeholder="Search songs or artists" label="Search songs to add" />
  <ul class="pick">
    {#each songs as r (r.id)}
      <li><div class="txt"><b>{r.title}</b><span>{r.artist ?? 'Unknown artist'}{r.bpm ? ` · ${Math.round(r.bpm)} BPM` : ''}{r.key ? ` · ${r.key}` : ''}</span></div>
        <button class="amp-btn small primary" onclick={() => importSong(r)} aria-label="Add {r.title} to Lab">Add</button></li>
    {:else}<li class="dim">{query ? `No songs match “${query}”.` : 'Your library is empty. Add music in Library first.'}</li>{/each}
  </ul>
  {#snippet actions()}<button class="amp-btn" onclick={() => (picking = false)}>Close</button>{/snippet}
</Dialog>

<style>
  .fxrow { display: flex !important; align-items: center; gap: 10px; }
  .fxrow > :global(:first-child) { order: 3; margin-left: auto; }
  .fxrow .fxt { order: 1; }
  .fxrow .fxt span { display: none; }
  .fxrow .fxt b { font-weight: 600; font-size: 14px; }
  .fxrow input[type=range] { display: none; order: 2; width: 90px; }
  .fxrow:has([aria-checked="true"]) input[type=range] { display: block; }
  .drop { display: flex; justify-content: space-between; align-items: center; width: 100%; height: 36px; padding: 0 12px; border-radius: 8px; border: 1px solid var(--amp-edge); background: var(--amp-well); color: var(--amp-text); font: 600 13px var(--amp-font); cursor: pointer; }
  /* Issue 360 Lab mockup, second pass: one-line header, plain tools, slim track heads, effects list. */
  .head { align-items: center !important; }
  .head .titles { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; }
  .tline .lname { font-size: 32px !important; }
  .tline .bar { font-size: 26px !important; }
  .tline .title { font-size: 20px !important; }
  .head .sub { margin: 0; font-size: 13px; }
  .tools { gap: 4px !important; align-items: center; }
  .tool { border: 0 !important; height: 34px !important; padding: 0 10px !important; border-radius: 8px !important; font-size: 13px !important; color: var(--amp-text-soft) !important; }
  .tool span { margin-right: 4px; }
  .tool.on { background: var(--amp-accent) !important; color: var(--amp-on-accent) !important; }
  .lhead { flex-direction: column !important; justify-content: center; gap: 6px !important; padding: 6px 8px !important; border-left: 0 !important; background: transparent !important; position: sticky; }
  .trow { display: flex; align-items: center; gap: 6px; padding-right: 14px; }
  .tname { font-size: 13px !important; }
  .msh button { width: 22px; height: 20px; border-radius: 4px; border: 1px solid var(--amp-edge); background: var(--amp-well); color: var(--amp-text-soft); font: 800 10px var(--amp-font); padding: 0; cursor: pointer; }
  .msh button.on { background: var(--amp-accent); border-color: var(--amp-accent); color: var(--amp-on-accent); }
  .tmeter { position: absolute; right: 4px; top: 10px; bottom: 10px; width: 4px; border-radius: 2px; background: linear-gradient(to top, var(--tone) var(--lv), var(--amp-raised) var(--lv)); }
  .wtitle { font-size: 15px; }
  .bin .list { grid-template-columns: repeat(auto-fill, minmax(220px, 1fr)) !important; }
  .bin li { flex-direction: row !important; align-items: center; }
  .tline { display: flex; align-items: center; gap: 10px; }
  .tline .lname { font: 800 40px/1.1 var(--amp-font); }
  .tline .bar { font: 300 34px var(--amp-font); color: var(--amp-text-dim); }
  .tline .title { font: 800 30px var(--amp-font); width: auto; flex: 0 1 auto; min-width: 4ch; field-sizing: content; max-width: 60vw; margin-left: 0; }
  .tline { justify-content: flex-start; }
  .pen { color: var(--amp-text-muted); font-size: 18px; }
  .save { color: var(--amp-warn); }
  .save.ok { color: var(--amp-ok); }
  .tool.add { margin-left: auto; background: var(--amp-accent); color: var(--amp-on-accent); border-color: var(--amp-accent); font-weight: 800; }
  .tnum { display: inline-grid; place-items: center; width: 22px; height: 22px; border-radius: 6px; background: var(--tone); color: var(--amp-bg-deep); font: 800 12px var(--amp-font); flex: none; }
  .clip.sel { outline: 2px solid var(--amp-text); outline-offset: 0; }
  .hdl { position: absolute; top: 0; bottom: 0; width: 8px; background: var(--amp-text); cursor: ew-resize; z-index: 2; touch-action: none; }
  .hdl.l { left: -4px; border-radius: 4px 0 0 4px; } .hdl.r { right: -4px; border-radius: 0 4px 4px 0; }
  .bigs { display: flex; gap: 10px; flex-wrap: wrap; }
  .bigs .amp-btn { flex: 1 1 140px; height: 44px; font-size: 15px; justify-content: center; }
  .lab { flex: 1 1 100%; box-sizing: border-box; display: flex; flex-direction: column; gap: 14px; padding: 24px 24px 32px; min-width: 0; }
  @media (max-width: 720px) { .lab { padding: 12px 12px 24px; } }
  .head { display: flex; align-items: flex-start; gap: 12px; flex-wrap: wrap; }
  .head .titles { flex: 1 1 320px; min-width: 0; }
  h1 { margin: 0; font: 800 40px/1.1 var(--amp-font); }
  .title { width: 100%; max-width: 560px; font: 700 30px/1.15 var(--amp-font-display); color: var(--amp-text); background: transparent; border: 1px solid transparent; border-radius: var(--amp-radius-sm); padding: 0 4px; margin-left: -5px; }
  .title:hover, .title:focus { border-color: var(--amp-border); outline: none; }
  .sub { margin: 4px 0 0; color: var(--amp-text-muted); font-size: 14px; }
  .hacts { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
  .rec { border-color: color-mix(in srgb, var(--amp-danger) 70%, transparent); color: var(--amp-danger-soft); }
  .rec.on { background: color-mix(in srgb, var(--amp-danger) 16%, transparent); }
  .dot { display: inline-block; width: 10px; height: 10px; border-radius: 50%; background: var(--amp-danger); }
  .dot.live { animation: blink 1s infinite; }
  @keyframes blink { 50% { opacity: .3 } }
  .onbtn { background: var(--amp-selected); border-color: var(--amp-accent); color: var(--amp-accent); }
  .snap { gap: 4px; }
  .snap select { border: 0; background: transparent; color: var(--amp-text); font: 700 14px var(--amp-font); }
  .meter { height: 4px; border-radius: 2px; background: var(--amp-raised); overflow: hidden; }
  .meter span { display: block; height: 100%; background: var(--amp-danger); }
  .tools { display: flex; gap: 8px; flex-wrap: wrap; }
  .tool { height: 36px; padding: 0 14px; border-radius: var(--amp-radius-pill); border: 1px solid var(--amp-border); background: transparent; color: var(--amp-text); font: 700 14px var(--amp-font); cursor: pointer; }
  .tool:hover:not(:disabled) { background: var(--amp-raised-low); }
  .tool.on { border: 0; background: var(--amp-accent); color: var(--amp-on-accent); }
  .tool:disabled { opacity: .45; cursor: default; }
  .cols { display: grid; grid-template-columns: minmax(0, 1fr) minmax(280px, 330px); gap: 16px; align-items: start; }
  .cols.solo { grid-template-columns: minmax(0, 1fr); }
  @media (max-width: 1100px) { .cols { grid-template-columns: minmax(0, 1fr); } }
  .left, .right { display: flex; flex-direction: column; gap: 16px; min-width: 0; }
  .panel { display: flex; flex-direction: column; gap: 10px; padding: 14px; border-radius: var(--amp-radius-lg); background: var(--amp-panel); border: 1px solid var(--amp-line); min-width: 0; }
  h2 { margin: 0; font: 700 18px var(--amp-font-display); }
  .meta { font-size: 12px; color: var(--amp-text-muted); }
  .grow { flex: 1; }
  .row, .pair { display: flex; gap: 8px; flex-wrap: wrap; align-items: center; }
  .empty { align-items: flex-start; padding: 28px 18px; }
  .empty span { color: var(--amp-text-soft); font-size: 13px; max-width: 560px; }

  .timeline { position: relative; overflow-x: auto; cursor: text; }
  .lanes { position: relative; min-width: 100%; padding-top: 24px; }
  .ruler { position: absolute; top: 0; left: 0; right: 0; height: 22px; }
  .ruler span { position: absolute; top: 4px; font-size: 11px; color: var(--amp-text-dim); transform: translateX(-50%); }
  .lane { height: 88px; display: flex; align-items: stretch; border-top: 1px solid var(--amp-line); }
  .lhead { left: 0; z-index: 2; width: 170px; margin: 4px 8px 4px 0; padding: 8px 10px; box-sizing: border-box; display: flex; flex-direction: column; gap: 4px; border-radius: var(--amp-radius); border-left: 3px solid var(--tone); background: var(--amp-raised-low); }
  .tname { width: 100%; font: 700 14px var(--amp-font); color: var(--amp-text); background: transparent; border: 1px solid transparent; border-radius: 4px; padding: 0 2px; }
  .tname:hover, .tname:focus { border-color: var(--amp-border); outline: none; }
  .tsrc { font-size: 12px; color: var(--amp-text-muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .clip { position: absolute; height: 80px; box-sizing: border-box; border-radius: 6px; background: color-mix(in srgb, var(--tone) 32%, var(--amp-panel)); border: 1px solid var(--tone); color: var(--tone); overflow: hidden; cursor: grab; touch-action: none; display: flex; flex-direction: column; }
  .clip.sel { outline: 2px solid var(--amp-text); outline-offset: 1px; }
  .clip small { flex: none; padding: 2px 6px; background: var(--tone); color: var(--amp-bg-deep); font: 700 11px var(--amp-font); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; pointer-events: none; }
  .cw { flex: 1; min-height: 0; padding: 2px 0; }
  .fade { position: absolute; top: 18px; bottom: 0; pointer-events: none; }
  .fade.in { left: 0; background: linear-gradient(to right, var(--amp-bg-deep), transparent); opacity: .7; }
  .fade.out { right: 0; background: linear-gradient(to left, var(--amp-bg-deep), transparent); opacity: .7; }
  .playhead { position: absolute; top: 20px; bottom: 0; width: 2px; background: var(--amp-text); pointer-events: none; z-index: 3; }
  .tlfoot { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .zoom { display: flex; align-items: center; gap: 6px; font-size: 12px; color: var(--amp-text-dim); }
  .hint { margin-left: auto; font-size: 12px; color: var(--amp-text-dim); }

  .whead { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .mixwave { position: relative; height: 84px; display: flex; align-items: center; gap: 2px; cursor: text; }
  .mixwave span { flex: 1; min-height: 3px; border-radius: 1px; opacity: .85; }
  .mixwave i { position: absolute; top: 0; bottom: 0; font-style: normal; pointer-events: none; }
  .mixwave .head { width: 2px; background: var(--amp-text); }
  .mixwave .sel { background: color-mix(in srgb, var(--amp-text) 10%, transparent); border-left: 1px solid var(--amp-ok); border-right: 1px solid var(--amp-danger); }
  .mark { top: -2px !important; bottom: auto !important; padding: 1px 5px; border-radius: 3px; font: 700 10px var(--amp-font); transform: translateX(-50%); }
  .mark.in { background: var(--amp-ok); color: var(--amp-bg-deep); }
  .mark.out { background: var(--amp-danger); color: var(--amp-text); }
  .transport { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .tbtn { width: 40px; height: 40px; border: 1px solid var(--amp-border); border-radius: var(--amp-radius); background: transparent; color: var(--amp-text); font-size: 13px; cursor: pointer; }
  .tplay { width: 52px; height: 52px; border: 0; border-radius: 50%; background: var(--amp-accent); color: var(--amp-on-accent); font-size: 16px; cursor: pointer; }
  .time { font-size: 13px; color: var(--amp-text-muted); font-variant-numeric: tabular-nums; }
  .time b { font-size: 16px; color: var(--amp-text); }
  .fades { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; padding-top: 8px; border-top: 1px solid var(--amp-line); }
  .inb { border-color: color-mix(in srgb, var(--amp-ok) 60%, transparent); color: var(--amp-ok-soft); }
  .outb { border-color: color-mix(in srgb, var(--amp-danger) 60%, transparent); color: var(--amp-danger-soft); }
  .sep { width: 1px; height: 22px; background: var(--amp-line); margin: 0 4px; }
  .chip { min-width: 32px; height: 30px; padding: 0 8px; border: 1px solid var(--amp-border); border-radius: var(--amp-radius-sm); background: transparent; color: var(--amp-text); font: 700 12px var(--amp-font); cursor: pointer; }
  .chip.on { border: 0; background: var(--amp-gold); color: var(--amp-bg-deep); }
  .chip:disabled { opacity: .4; cursor: default; }

  .stack { display: flex; flex-direction: column; gap: 8px; }
  .fxrow { display: flex; align-items: center; gap: 10px; padding: 8px 10px; border-radius: var(--amp-radius-md); background: var(--amp-raised-low); }
  .fxt { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .fxt b { font-size: 14px; }
  .fxt span { font-size: 11px; color: var(--amp-text-muted); }
  .fxrow input[type=range] { width: 90px; accent-color: var(--amp-accent-violet); }
  .sub2 { display: flex; flex-direction: column; gap: 6px; padding: 0 4px; font-size: 12px; color: var(--amp-text-dim); }
  select { font: inherit; font-size: 13px; padding: 4px 8px; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-field); color: var(--amp-text); }

  .bin .list { list-style: none; margin: 0; padding: 0; display: grid; grid-template-columns: repeat(auto-fill, minmax(230px, 1fr)); gap: 8px; }
  .bin li { display: flex; flex-direction: column; gap: 4px; padding: 8px; border-radius: var(--amp-radius); background: var(--amp-raised-low); }
  .bin li.on { outline: 1px solid var(--amp-accent); }
  .wave { height: 26px; color: var(--amp-accent); opacity: .8; }
  .rmeta { display: flex; gap: 8px; align-items: center; font-size: 12px; color: var(--amp-text-dim); }
  .name { flex: 1; min-width: 0; font: 600 13px var(--amp-font); color: var(--amp-text); background: transparent; border: 1px solid transparent; border-radius: 4px; padding: 2px 4px; }
  .name:hover, .name:focus { border-color: var(--amp-border); outline: none; }
  .acts { display: flex; gap: 6px; flex-wrap: wrap; }
  .ghost { background: transparent; }
  .danger { color: var(--amp-danger-soft); }
  .pick { list-style: none; margin: 10px 0 0; padding: 0; max-height: 50vh; overflow: auto; display: flex; flex-direction: column; gap: 4px; }
  .pick li { display: flex; align-items: center; gap: 10px; padding: 8px; border-radius: var(--amp-radius-sm); background: var(--amp-raised-low); }
  .txt { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .txt span { font-size: 12px; color: var(--amp-text-muted); }
  .note { margin: 0; padding: 10px 12px; border-radius: var(--amp-radius); background: color-mix(in srgb, var(--amp-info) 14%, transparent); font-size: 13px; }
  .dim { margin: 0; color: var(--amp-text-dim); font-size: 13px; }
  .fine { margin: 0; font-size: 12px; color: var(--amp-text-dim); }
  .link { background: none; border: 0; padding: 0; font: inherit; color: var(--amp-accent); text-decoration: underline; cursor: pointer; }
</style>
