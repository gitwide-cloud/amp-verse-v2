import { call } from '../../lib/engine'

export interface Profile { id: string, uin?: string, name: string, child: boolean, mine?: boolean }
export interface Directory { enabled: boolean, host: boolean, me: Profile & { admin: boolean }, profiles: Profile[] }
export interface Contact {
  id: number, sender: string, recipient: string, accepted: boolean, sender_approved: boolean, recipient_approved: boolean
}
export interface Message {
  id: number, sender: string, name: string, body: string, created: number, bytes: number | null, folder?: boolean, transfer?: 'uploading' | 'ready' | 'delivered' | 'expired' | null, accepted: boolean | null
}
export interface Integrations { immich: boolean, origin: string, google: boolean, allow_share: boolean }
export interface Album { id: number, title: string, url: string, provider: 'google' | 'immich', owner: string }

export function icq<T>(op: string, input: object = {}, peer?: string, child?: string) {
  return call<T>('server', 'icq', { op, input, peer, child })
}

export async function contacts(child?: string) {
  const rows: Contact[] = []
  while (true) {
    const page = await icq<{ contacts: Contact[] }>('contacts', { after: rows.at(-1)?.id ?? 0 }, undefined, child)
    rows.push(...page.contacts)
    if (page.contacts.length < 100) return rows
  }
}

export function errorText(e: unknown) {
  return e instanceof Error ? e.message : 'Couldn’t load ICQ. Check your server connection.'
}
