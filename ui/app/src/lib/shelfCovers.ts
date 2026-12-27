// Book artwork from the Bookshelf boards. Keep volumes in a series together visually.
const covers = [
  '160deg, rgb(44 47 56), rgb(90 96 112)',
  '160deg, rgb(138 20 20), rgb(200 50 30)',
  '160deg, rgb(58 42 26), rgb(200 130 58)',
  '160deg, rgb(74 26 26), rgb(168 74 58)',
  '160deg, rgb(14 74 74), rgb(58 154 138)',
  '180deg, rgb(90 26 10), rgb(224 100 42) 55%, rgb(242 180 90)',
  '160deg, rgb(22 58 85), rgb(42 106 138)',
  '160deg, rgb(37 64 40), rgb(93 122 64) 70%, rgb(185 155 75)',
  '160deg, rgb(14 42 58), rgb(30 106 138) 60%, rgb(224 232 240)',
  '160deg, rgb(49 38 77), rgb(102 82 133)',
]

export function coverBackground(book: {id: string, series?: string | null, cover?: string | null}) {
  if (book.cover) return 'center / cover no-repeat url(' + JSON.stringify(book.cover) + ')'
  let hash = 0
  for (const c of book.series?.trim() || book.id) hash = (hash * 31 + c.charCodeAt(0)) >>> 0
  return 'linear-gradient(' + covers[hash % covers.length] + ')'
}