// Song section colours, shared by cue pads and the overview lanes (issue 360):
// intro and outro blue, verse yellow, build and break violet, drop red.
export function sectionTone(kind: string | null | undefined): string | null {
  const k = (kind ?? '').toLowerCase()
  if (/drop/.test(k)) return 'var(--amp-danger)'
  if (/build|break|bridge/.test(k)) return 'var(--amp-accent-violet)'
  if (/verse|vocal|chorus/.test(k)) return 'var(--amp-deck-a)'
  if (/intro|outro|^in$|^out$|cue_in|cue_out/.test(k)) return 'var(--amp-info)'
  return null
}

// Only structural cues define colours. Cue pads and labels stay independent.
export function spectrum(cues: {seconds: number, kind: string, label: string}[], duration: number, energy: number[] = []) {
  const intro = 'var(--amp-info)'
  const marks = cues.flatMap(c => {
    const tone = sectionTone(c.kind) ?? sectionTone(c.label)
    return tone && c.seconds >= 0 && c.seconds < duration ? [{ seconds: c.seconds, tone }] : []
  }).sort((a, b) => a.seconds - b.seconds)
  if (marks.some(m => m.tone !== intro)) return [{ seconds: 0, tone: intro }, ...marks]
  const colors = [intro, 'var(--amp-deck-a)', 'var(--amp-accent-violet)', 'var(--amp-danger)']
  const low = Math.min(...energy), range = Math.max(...energy) - low
  const bands = [{ seconds: 0, tone: intro }]
  for (let i = 0; i < energy.length; i++) {
    const level = range > 0.04 ? (energy[i] - low) / range : energy[i]
    const tone = colors[level < 0.25 ? 0 : level < 0.5 ? 1 : level < 0.75 ? 2 : 3]
    if (!i) bands[0].tone = tone
    else if (tone !== bands[bands.length - 1].tone) bands.push({ seconds: duration * i / energy.length, tone })
  }
  return bands
}
