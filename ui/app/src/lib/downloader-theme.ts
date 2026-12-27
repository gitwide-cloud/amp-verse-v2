// The Downloader's own look (issue 360, Pedro's "Matrix meets Tron"): it overrides the shared
// tokens inside the Downloader only, so the menu and player bar keep the normal look.
export const DOWNLOADER_THEME = [
  '--amp-bg: #020805', '--amp-bg-deep: #010402', '--amp-panel: #03110a', '--amp-field: #020c07',
  '--amp-selected: #06261a', '--amp-raised-low: #052014', '--amp-raised: #0b3322',
  '--amp-line: rgba(36, 232, 255, .18)', '--amp-border: rgba(36, 232, 255, .38)',
  '--amp-text: #e8fff1', '--amp-text-soft: #b9f5d6', '--amp-text-muted: #6fcfa0', '--amp-text-dim: #4a9a74',
  '--amp-accent: #39ff8f', '--amp-on-accent: #02140a', '--amp-ok: #39ff8f', '--amp-ok-soft: #9fffc9',
  '--amp-danger: #ff3b6b', '--amp-danger-soft: #ff8aa6', '--amp-warn: #ffd23f', '--amp-warn-soft: #ffe58a',
  '--amp-info: #24e8ff', '--amp-info-soft: #8ff4ff',
  '--dl-cyan: #24e8ff', '--dl-mono: "Share Tech Mono", ui-monospace, Consolas, monospace',
  '--dl-title: linear-gradient(90deg, #ffffff 0%, #e8fff1 35%, #39ff8f 100%)',
  '--dl-bar: linear-gradient(90deg, #ffd23f, #39ff8f 60%, #24e8ff)',
  '--dl-glow: drop-shadow(0 0 8px rgba(57, 255, 143, .55)) drop-shadow(2px 0 0 rgba(36, 232, 255, .55)) drop-shadow(-2px 0 0 rgba(255, 59, 107, .25))',
].join('; ')

/** Katakana and digits for the faint rain columns behind the screen. */
export function rainColumns(n = 18, len = 22): string[] {
  const chars = 'アイウエオカキクケコサシスセソタチツテトナニヌネノ0123456789'
  let seed = 7
  const rnd = () => (seed = (seed * 9301 + 49297) % 233280) / 233280
  return Array.from({ length: n }, () => Array.from({ length: len }, () => chars[Math.floor(rnd() * chars.length)]).join(''))
}
