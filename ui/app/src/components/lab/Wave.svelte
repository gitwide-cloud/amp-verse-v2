<script lang="ts">
  // A waveform from Lab's timeline peaks (0…32768 per column), drawn as one SVG path.
  interface Props { peaks: number[], from?: number, to?: number, tone?: string }
  let { peaks, from = 0, to = 1, tone = 'currentColor' }: Props = $props()
  const path = $derived.by(() => {
    const a = Math.floor(from * peaks.length), b = Math.max(a + 1, Math.ceil(to * peaks.length))
    const part = peaks.slice(a, b)
    if (!part.length) return ''
    const max = Math.max(1, ...part)
    const n = part.length
    let d = 'M0 50'
    part.forEach((p, i) => { d += ` L${(i / n) * 1000} ${50 - (p / max) * 48}` })
    for (let i = n - 1; i >= 0; i--) d += ` L${(i / n) * 1000} ${50 + (part[i] / max) * 48}`
    return d + ' Z'
  })
</script>

<svg viewBox="0 0 1000 100" preserveAspectRatio="none" aria-hidden="true"><path d={path} fill={tone} /></svg>

<style> svg { display: block; width: 100%; height: 100%; } </style>
