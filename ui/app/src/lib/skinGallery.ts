import { call } from './engine'
import type { SkinInfo } from './skin.svelte'

const root = 'https://raw.githubusercontent.com/gitwide-cloud/amp-verse-v2/main/skins/'
const maxSize = 25 * 1024 * 1024
export type Entry = Pick<SkinInfo, 'id' | 'name' | 'description' | 'author' | 'version'> & { size: number, sha256: string }
type Result = { skin: SkinInfo, report: { file: string, line?: number, level: string, message: string }[] }

async function download(path: string, limit: number) {
  const options = { credentials: 'omit', redirect: 'error', signal: AbortSignal.timeout(30000) } as const
  let res = await fetch(root + path, options).catch(() => null)
  if (!res?.ok) {
    res = await fetch('https://api.github.com/repos/gitwide-cloud/amp-verse-v2/contents/skins/' + path + '?ref=main', {
      ...options, headers: { Accept: 'application/vnd.github.raw+json' }
    })
  }
  if (!res.ok || !res.body) throw new Error('Could not reach the GitHub skin library. Check your connection and try again.')
  const reader = res.body.getReader()
  const chunks: BlobPart[] = []
  let size = 0
  while (true) {
    const { done, value } = await reader.read()
    if (done) break
    size += value.byteLength
    if (size > limit) {
      await reader.cancel()
      throw new Error('The download exceeds the expected size.')
    }
    chunks.push(new Uint8Array(value))
  }
  return new Blob(chunks)
}

export async function gallery(): Promise<Entry[]> {
  const index = JSON.parse(await (await download('index.json', 512 * 1024)).text())
  if (index.schema !== 1 || !Array.isArray(index.skins) || !index.skins.every((s: Entry) =>
    s && typeof s.id === 'string' && /^[a-z0-9-]{2,41}$/.test(s.id) && typeof s.name === 'string' &&
    Number.isInteger(s.size) && s.size > 0 && s.size <= maxSize && /^[a-f0-9]{64}$/.test(s.sha256)
  )) throw new Error('The skin catalog is invalid.')
  return index.skins
}

export async function getPackage(entry: Entry) {
  const name = entry.id + '.ampskin'
  const blob = await download(name, entry.size)
  const bytes = await crypto.subtle.digest('SHA-256', await blob.arrayBuffer())
  const hash = Array.from(new Uint8Array(bytes), b => b.toString(16).padStart(2, '0')).join('')
  if (blob.size !== entry.size || hash !== entry.sha256) throw new Error('Skin download did not match the catalog. Try again.')
  return new File([blob], name)
}

export async function installSkin(file: File): Promise<Result> {
  if (!/\.(ampskin|wsz)$/i.test(file.name)) throw new Error('Select an .ampskin or .wsz file.')
  if (!file.size || file.size > maxSize) throw new Error('Choose a nonempty skin up to 25 MB.')
  const chunk = 768 * 1024
  const upload_id = crypto.getRandomValues(new Uint32Array(4)).join('-')
  for (let offset = 0; offset < file.size; offset += chunk) {
    const bytes = new Uint8Array(await file.slice(offset, offset + chunk).arrayBuffer())
    let raw = ''
    for (let i = 0; i < bytes.length; i += 8192) raw += String.fromCharCode(...bytes.subarray(i, i + 8192))
    const last = offset + bytes.length === file.size
    const params = { name: file.name, data_base64: btoa(raw), offset, last, upload_id }
    if (last) return call<Result>('skins', 'import', params)
    const { received } = await call<{ received: number }>('skins', 'import', params)
    if (received !== offset + bytes.length) break
  }
  throw new Error('The transfer was interrupted. Select the skin again.')
}
