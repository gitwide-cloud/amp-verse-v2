export type Share = { kind: 'book' | 'note' | 'list', title: string, id: string, text?: string, owner?: string, radio?:import('../../lib/radio.svelte').Radio }
const prefix = 'AMP-SHARE:1:'
export const encodeShare = (s: Share) => prefix + JSON.stringify(s)

export function readShare(body: string): Share | undefined {
  if (!body.startsWith(prefix)) return
  try {
    const s = JSON.parse(body.slice(prefix.length))
    if (typeof s?.title !== 'string' || !s.title.trim() || typeof s.id !== 'string') return
    if (s.kind === 'note' && typeof s.text === 'string' && !s.id) return s
    if (s.kind === 'book' && /^[a-f0-9]{64}$/i.test(s.id)) return s
    if (s.kind === 'list' && (s.owner === undefined || (typeof s.owner === 'string' && /^[a-zA-Z0-9_:-]{1,256}$/.test(s.owner))) && /^[a-zA-Z0-9_:-]{1,256}$/.test(s.id)) return s
  } catch { /* Ordinary chat text can start with the same prefix. */ }
}