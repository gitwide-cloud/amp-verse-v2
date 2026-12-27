import { tileColor } from './library'

export function coverBackground(book: {id: string, cover?: string | null}) {
  if (book.cover) return 'center / cover no-repeat url(' + JSON.stringify(book.cover) + ')'
  const ink = tileColor(book.id)
  return `linear-gradient(165deg, color-mix(in srgb, ${ink} 50%, black), color-mix(in srgb, ${ink} 74%, grey) 76%, color-mix(in srgb, ${ink} 46%, wheat))`
}