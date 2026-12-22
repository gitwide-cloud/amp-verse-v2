// Animated app icon while music plays: the spectrum bars over AMP⚡VERSE (no rings).
// When DJ is playing, a glowing ring sweeps around it. When nothing plays, the normal icon returns.
// Drawn here, then shown as the browser tab icon and, in the Windows app, the taskbar icon
// (host command `set_taskbar_icon`, issue #55). Bars follow `player.spectrum` when the Player
// sends it (#28); until then they move on their own while something plays.
import { hostCommand, inApp } from '@amp/api'
import { listen } from './engine'
import { player } from './player.svelte'

const SIZE = 64
const BARS = 9
const FPS = 8

class TaskbarIcon {
  djPlaying = $state(false)
  private started = false
  private timer: ReturnType<typeof setInterval> | undefined
  private canvas: HTMLCanvasElement | null = null
  private levels = new Array(BARS).fill(0.2)
  private target = new Array(BARS).fill(0.2)
  private real: number[] | null = null
  private realAt = 0
  private tick = 0
  private hostOk = true
  private staticHref = '/favicon.ico'

  start() {
    if (this.started || typeof document === 'undefined') return
    this.started = true
    listen(['player.spectrum'], ev => {
      const bands = (ev.data as { bands?: number[] }).bands
      if (!Array.isArray(bands) || !bands.length) return
      // 76 log-spaced bands → 9 bars (average each slice), 0–255 → 0–1
      const per = bands.length / BARS
      this.real = Array.from({ length: BARS }, (_, i) => {
        const slice = bands.slice(Math.floor(i * per), Math.max(Math.floor(i * per) + 1, Math.floor((i + 1) * per)))
        return Math.min(1, slice.reduce((a, b) => a + b, 0) / slice.length / 255)
      })
      this.realAt = performance.now()
    })
    listen(['dj.decks'], ev => {
      const s = ev.data as { a?: { playing?: boolean }, b?: { playing?: boolean } }
      this.djPlaying = !!(s.a?.playing || s.b?.playing)
      this.update()
    })
    $effect.root(() => { $effect(() => { player.status; this.update() }) })
  }

  private get playing() { return player.status === 'playing' || this.djPlaying }

  private update() {
    if (this.playing && !this.timer) {
      this.timer = setInterval(() => this.frame(), 1000 / FPS)
      this.frame()
    } else if (!this.playing && this.timer) {
      clearInterval(this.timer); this.timer = undefined
      this.restore()
    }
  }

  private restore() {
    setFavicon(this.staticHref)
    if (inApp() && this.hostOk) hostCommand('set_taskbar_icon', { png: null }).catch(() => (this.hostOk = false))
  }

  private frame() {
    this.tick++
    const fresh = this.real && performance.now() - this.realAt < 500
    for (let i = 0; i < BARS; i++) {
      if (fresh) this.target[i] = this.real![i]
      else if (this.tick % 2 === 0) {
        // No audio feed yet: a lively, music-like bounce (bass side taller), new targets every other frame.
        const shape = 0.55 + 0.35 * Math.sin((i / (BARS - 1)) * Math.PI * 0.9)
        this.target[i] = Math.max(0.12, Math.min(1, shape * (0.45 + Math.random() * 0.75)))
      }
      this.levels[i] += (this.target[i] - this.levels[i]) * (fresh ? 0.8 : 0.55)
    }
    const png = this.draw()
    if (!png) return
    setFavicon(png)
    if (inApp() && this.hostOk) {
      const bytes = Array.from(atob(png.split(',')[1]), c => c.charCodeAt(0))
      hostCommand('set_taskbar_icon', { png: bytes }).catch(() => (this.hostOk = false))
    }
  }

  /** One 64×64 frame as a PNG data URL. */
  draw(): string | null {
    this.canvas ??= Object.assign(document.createElement('canvas'), { width: SIZE, height: SIZE })
    const g = this.canvas.getContext('2d'); if (!g) return null
    const s = SIZE
    g.clearRect(0, 0, s, s)
    // Dark tile, no ring.
    g.fillStyle = '#0b0b0d'
    roundRect(g, 1, 1, s - 2, s - 2, 13); g.fill()

    // DJ: a glowing ring sweeping around the tile.
    if (this.djPlaying) {
      const a = (this.tick / FPS) * Math.PI * 1.2
      g.save()
      g.lineWidth = 3
      g.shadowColor = '#ff9d00'; g.shadowBlur = 6
      const ring = g.createConicGradient(a, s / 2, s / 2)
      ring.addColorStop(0, '#ffd229'); ring.addColorStop(0.18, '#ff8a00'); ring.addColorStop(0.35, 'rgba(255,138,0,0.15)')
      ring.addColorStop(0.65, 'rgba(255,138,0,0.15)'); ring.addColorStop(0.82, '#ff8a00'); ring.addColorStop(1, '#ffd229')
      g.strokeStyle = ring
      roundRect(g, 3.5, 3.5, s - 7, s - 7, 11); g.stroke()
      g.restore()
    }

    // Spectrum bars, orange to gold, top half.
    const top = 8, bottom = 28, left = 10, width = s - 20, gap = 1.6
    const bw = (width - gap * (BARS - 1)) / BARS
    const grad = g.createLinearGradient(0, bottom, 0, top)
    grad.addColorStop(0, '#ff7a00'); grad.addColorStop(0.6, '#ffb000'); grad.addColorStop(1, '#ffe066')
    g.fillStyle = grad
    for (let i = 0; i < BARS; i++) {
      const h = Math.max(2, this.levels[i] * (bottom - top))
      // segmented look like the logo's equalizer
      for (let y = bottom; y > bottom - h; y -= 3) g.fillRect(left + i * (bw + gap), y - 2.2, bw, 2.2)
    }

    // AMP + bolt, chrome, italic.
    const chrome = g.createLinearGradient(0, 31, 0, 47)
    chrome.addColorStop(0, '#ffffff'); chrome.addColorStop(0.5, '#c9ced6'); chrome.addColorStop(0.55, '#8a919c'); chrome.addColorStop(1, '#e8ebf0')
    g.fillStyle = chrome
    g.font = 'italic 900 17px Saira, "Arial Black", "Segoe UI Black", Impact, sans-serif'
    g.textBaseline = 'alphabetic'
    g.fillText('AMP', 8, 46)
    const ampW = g.measureText('AMP').width
    // bolt (same shape as the Logo component), gold
    g.save()
    g.translate(8 + ampW + 0.5, 28.5); g.scale(0.205, 0.195)
    g.fillStyle = '#ffd229'; g.shadowColor = '#ffb000'; g.shadowBlur = 8
    g.beginPath(); g.moveTo(44, 0); g.lineTo(10, 56); g.lineTo(30, 56); g.lineTo(16, 100); g.lineTo(52, 40); g.lineTo(32, 40); g.closePath(); g.fill()
    g.restore()
    // VERSE, smaller, spaced
    g.fillStyle = chrome
    g.font = 'italic 800 10px Saira, "Arial Black", "Segoe UI Black", sans-serif'
    g.fillText('V E R S E', 13, 56)

    return this.canvas.toDataURL('image/png')
  }
}

function roundRect(g: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, r: number) {
  g.beginPath(); g.roundRect(x, y, w, h, r)
}

function setFavicon(href: string) {
  let link = document.querySelector<HTMLLinkElement>('link[rel="icon"][data-amp-live]')
  if (!link) {
    link = document.createElement('link'); link.rel = 'icon'; link.dataset.ampLive = ''
    document.head.appendChild(link)
  }
  link.href = href
}

export const taskbarIcon = new TaskbarIcon()
