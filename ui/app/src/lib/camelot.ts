// Camelot wheel helpers for "Fits last song" (issue 360): same key, ±1 on the wheel, or the
// relative major/minor; and tempo within ±6 %.
export function camelotFits(a: string | null | undefined, b: string | null | undefined): boolean {
  const pa = /^(\d{1,2})([AB])$/i.exec(a ?? ''), pb = /^(\d{1,2})([AB])$/i.exec(b ?? '')
  if (!pa || !pb) return false
  const na = +pa[1], nb = +pb[1], la = pa[2].toUpperCase(), lb = pb[2].toUpperCase()
  if (la === lb) { const d = Math.abs(na - nb) % 12; return d === 0 || d === 1 || d === 11 }
  return na === nb
}
export function bpmFits(a: number | null | undefined, b: number | null | undefined, pct = 6): boolean {
  if (!a || !b) return false
  for (const x of [b, b * 2, b / 2]) if (Math.abs(a - x) / x <= pct / 100) return true
  return false
}
