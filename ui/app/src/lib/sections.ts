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
