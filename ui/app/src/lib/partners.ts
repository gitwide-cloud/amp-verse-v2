// Partner servers (spec #57): types for the server engine's partner methods, until ts-rs generates them.
export type Visibility = 'public' | 'unlisted' | 'private'
export interface SyncSettings {
  mode: 'off' | 'playlists' | 'all', playlists: string[], folders: string[], every_days: number,
  window: { start: string, end: string }, max_mbps: number | null, disk_limit_gb: number,
}
export interface Partner {
  id: string, name: string, address: string, mode: 'direct' | 'tailscale', online: boolean, last_seen: number,
  sync: SyncSettings, sharing: 'on' | 'paused',
  stats: { songs_copied: number, bytes_copied: number, last_run: number | null, next_run: number | null },
}
export interface PartnerInvite { code: string, certificate: string, fingerprint: string, address: string, qr_svg: string }
export interface Estimate { songs: number, bytes: number, free_bytes: number, fits: boolean }
export interface CopyProgress { job: number, partner: string, done: number, total: number, bytes: number, state: string, message?: string }
export interface AccessRequest { request: string, partner: string, partner_name?: string, songs: { id: string, title: string, artist: string }[], at: number, answer?: 'once' | 'always' | 'no' }

export const MAX_PARTNERS = 4
export const LEVELS: { id: Visibility, name: string, about: string }[] = [
  { id: 'public', name: 'Public', about: 'Home, partner servers and your circles' },
  { id: 'unlisted', name: 'Unlisted', about: 'Home only. Partners can ask for it' },
  { id: 'private', name: 'Private', about: 'Only on this device' },
]

export function bytes(n: number) {
  if (n >= 1e12) return `${(n / 1e12).toFixed(1)} TB`
  if (n >= 1e9) return `${(n / 1e9).toFixed(n >= 1e11 ? 0 : 1)} GB`
  if (n >= 1e6) return `${Math.round(n / 1e6)} MB`
  return `${Math.max(1, Math.round(n / 1e3))} KB`
}
export function ago(ms: number | null) {
  if (!ms) return 'never'
  const s = Math.round((Date.now() - ms) / 1000)
  if (s < 60) return 'just now'
  if (s < 3600) return `${Math.round(s / 60)} min ago`
  if (s < 86400) return `${Math.round(s / 3600)} h ago`
  return `${Math.round(s / 86400)} days ago`
}
export function when(ms: number | null) {
  if (!ms) return 'not scheduled'
  return new Date(ms).toLocaleString([], { weekday: 'short', hour: 'numeric', minute: '2-digit' })
}
/** The invite as one line to copy to the other server: AMP-PARTNER.<base64 json>. */
export function inviteText(i: PartnerInvite) {
  return `AMP-PARTNER.${btoa(JSON.stringify({ address: i.address, certificate: i.certificate, code: i.code }))}`
}
export function readInvite(text: string): { address: string, certificate: string, code: string } | null {
  const m = text.trim().match(/^AMP-PARTNER\.([A-Za-z0-9+/=]+)$/)
  if (!m) return null
  try { const v = JSON.parse(atob(m[1])); return v.address && v.certificate && v.code ? v : null } catch { return null }
}
