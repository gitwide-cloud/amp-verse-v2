// Lab helpers: play a recording in the page, save one as a WAV file, and record the microphone.
// Lab audio is 48 kHz, 16-bit stereo (lab editor::spec).
import type { Pcm, WavChunk } from '@amp/api/lab'
import { call } from './engine'

export const RATE = 48000

export function clock(frames: number) {
  const s = Math.max(0, frames / RATE)
  return `${Math.floor(s / 60)}:${(s % 60).toFixed(1).padStart(4, '0')}`
}

/** Plays a recording from `from` frames, a second at a time (read_audio). Returns stop(). */
export function play(recording: string, from = 0, onpos?: (frame: number) => void, onend?: () => void): () => void {
  return stream(offset => call<Pcm>('lab', 'read_audio', { recording, offset }), from, onpos, onend)
}

/** Plays a project's whole mix from `from` frames (project_read), with optional effects. Returns stop(). */
export function playMix(project: string, from = 0, fx?: unknown, onpos?: (frame: number) => void, onend?: () => void): () => void {
  return stream(offset => call<Pcm>('lab', 'project_read', { project, offset, ...(fx ? { fx } : {}) }), from, onpos, onend)
}

function stream(read: (offset: number) => Promise<Pcm>, from: number, onpos?: (frame: number) => void, onend?: () => void): () => void {
  const ctx = new AudioContext({ sampleRate: RATE })
  let stopped = false
  let at = ctx.currentTime + 0.15
  const start = at
  const nodes: AudioBufferSourceNode[] = []
  let timer: number | undefined
  async function pump(offset: number) {
    while (!stopped) {
      let chunk: Pcm
      try { chunk = await read(offset) } catch { break }
      const frames = chunk.samples.length / 2
      if (!frames) break
      const buf = ctx.createBuffer(2, frames, RATE)
      const l = buf.getChannelData(0), r = buf.getChannelData(1)
      for (let i = 0; i < frames; i++) { l[i] = chunk.samples[2 * i] / 32768; r[i] = chunk.samples[2 * i + 1] / 32768 }
      const node = ctx.createBufferSource(); node.buffer = buf; node.connect(ctx.destination); node.start(at)
      nodes.push(node); at += frames / RATE
      offset += frames
      if (offset >= chunk.total) { node.onended = () => { if (!stopped) { finish(); onend?.() } }; break }
      // Stay about two seconds ahead of what's playing.
      while (!stopped && at - ctx.currentTime > 2) await new Promise(r => setTimeout(r, 250))
    }
  }
  function finish() { stopped = true; clearInterval(timer); nodes.forEach(n => { try { n.stop() } catch { /* not started */ } }); ctx.close().catch(() => {}) }
  if (onpos) timer = window.setInterval(() => onpos(from + Math.max(0, (ctx.currentTime - start) * RATE)), 50)
  pump(from)
  return finish
}

/** Fetches a recording's WAV in chunks (export_wav) and saves it as a download. */
export async function saveWav(recording: string, name: string) {
  const parts: Uint8Array[] = []
  let offset = 0
  for (;;) {
    const c = await call<WavChunk>('lab', 'export_wav', { recording, byte_offset: offset })
    parts.push(Uint8Array.from(c.bytes))
    offset = c.byte_offset + c.bytes.length
    if (!c.bytes.length || offset >= c.total_bytes) break
  }
  const url = URL.createObjectURL(new Blob(parts as BlobPart[], { type: 'audio/wav' }))
  const a = Object.assign(document.createElement('a'), { href: url, download: `${name}.wav` })
  document.body.append(a); a.click(); a.remove()
  setTimeout(() => URL.revokeObjectURL(url), 10000)
}

/** Records the microphone into a new Lab recording (record_start, push_pcm, record_stop). */
export async function recordMic(onlevel?: (v: number) => void) {
  const stream = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false } })
  await call('lab', 'record_start')
  const ctx = new AudioContext({ sampleRate: RATE })
  const src = ctx.createMediaStreamSource(stream)
  // ScriptProcessor keeps this to one file; an AudioWorklet would need its own module.
  const proc = ctx.createScriptProcessor(4096, 2, 2)
  let pending: number[] = []
  let sending = Promise.resolve()
  const flush = () => {
    if (!pending.length) return
    const samples = pending; pending = []
    sending = sending.then(() => call('lab', 'push_pcm', { samples })).then(() => {}, () => {})
  }
  proc.onaudioprocess = e => {
    const l = e.inputBuffer.getChannelData(0)
    const r = e.inputBuffer.numberOfChannels > 1 ? e.inputBuffer.getChannelData(1) : l
    let peak = 0
    for (let i = 0; i < l.length; i++) {
      const a = Math.max(-1, Math.min(1, l[i])), b = Math.max(-1, Math.min(1, r[i]))
      pending.push(Math.round(a * 32767), Math.round(b * 32767))
      peak = Math.max(peak, Math.abs(a), Math.abs(b))
    }
    onlevel?.(peak)
    if (pending.length >= 48000) flush()
  }
  src.connect(proc); proc.connect(ctx.destination)
  return async (): Promise<string> => {
    proc.disconnect(); src.disconnect(); stream.getTracks().forEach(t => t.stop())
    flush(); await sending; await ctx.close()
    const r = await call<{ recording: string }>('lab', 'record_stop')
    return r.recording
  }
}
