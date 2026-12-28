import { icq } from './api'

type Progress = (text: string) => void

export async function sendFile(id: number, selected: File, target: string | undefined, progress: Progress) {
  let at = 0
  do {
    const block = new Uint8Array(await selected.slice(at,at + 24576).arrayBuffer())
    const data = btoa(String.fromCharCode(...block))
    const result = await icq<{next:number}>(target ? 'upload' : 'folder',{ action:'write', id, at, data },target)
    if (result.next !== at + block.length) throw new Error('Upload interrupted.')
    at = result.next
    progress('Sending ' + Math.round(100 * at / (selected.size || 1)) + '%')
  } while (at < selected.size)
}

export async function downloadFile(m: {id:number,bytes:number,body:string}, target: string|undefined, folder: boolean, link: number|undefined, progress: Progress, active: () => boolean) {
  const chunks: BlobPart[] = []
  let at = 0
  let receipt = ''
  do {
    if (!active()) return ''
    const result = await icq<{data:string,receipt?:string}>(folder ? 'folder' : 'download',{action:'read', link,id:m.id,at},target)
    const bytes = Uint8Array.from(atob(result.data), c => c.charCodeAt(0))
    if (bytes.length !== Math.min(24576,m.bytes-at)) throw new Error('Incomplete file. Try downloading again.')
    chunks.push(bytes.buffer)
    at += bytes.length
    receipt = result.receipt || ''
    progress('Downloading ' + Math.round(100 * at / (m.bytes || 1)) + '%')
  } while (at < m.bytes)
  if (!active()) return ''
  if (!folder && !receipt) throw new Error('Download was not confirmed by the server.')
  const anchor = document.createElement('a')
  anchor.href = URL.createObjectURL(new Blob(chunks,{ type:'application/octet-stream' }))
  anchor.download = m.body
  anchor.click()
  setTimeout(() => URL.revokeObjectURL(anchor.href),60000)
  return receipt
}

export type Link = { owner:string, link:number }

export async function receivedFolders() {
  const links: Link[] = []
  while (true) {
    const after = links.at(-1)?.link ?? 0
    const { folders } = await icq<{folders:Link[]}>('folder', {action:'received', after})
    links.push(...folders)
    if (folders.length < 100) return links
    if (links.at(-1)!.link <= after) throw new Error('Could not load more folders.')
  }
}
