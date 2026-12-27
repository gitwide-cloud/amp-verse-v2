import { call } from './engine'

export function sharedAudioLink(value: unknown): string | null {
  if (typeof value !== 'string') return null
  const link = value.match(/(?:^|\s)(https:\/\/[^\s<>"]+)/i)?.[1]
  if (!link || link.length > 8192) return null
  try {
    const url = new URL(link)
    return url.username || url.password ? null : link
  } catch { return null }
}

export async function sourceForLink(url: string, sources: string[]): Promise<string | null> {
  const { provider } = await call<{ provider: string | null }>('downloader', 'detect', { url })
  return provider && sources.includes(provider) ? provider : null
}
