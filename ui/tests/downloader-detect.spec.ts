import { test, expect } from '@playwright/test'
import { desktopDownloader } from './downloader-fixture'

test('Downloader reports a missing detector and retries YouTube Music', async ({page}) => {
  let available = false
  await page.routeWebSocket(/\/api$/, ws => {
    ws.onMessage(message => {
      const r = JSON.parse(String(message))
      if (r.kind !== 'request') return
      const ok = r.method === 'modules' ? desktopDownloader
        : r.method === 'providers' ? ['youtube']
        : r.method === 'detect' ? {provider:'youtube'}
        : r.method === 'resolve' ? {title:'Test', tracks:[], provider:'youtube'} : []
      const response = r.method === 'detect' && !available ? {error:{code:'not_found',message:'Missing detector'}} : {ok}
      ws.send(JSON.stringify({kind:'reply',id:r.id,...response}))
    })
  })
  await page.goto('http://127.0.0.1:18790/#/downloader')
  await page.getByLabel('Playlist link or search').fill('https://music.youtube.com/watch?v=fixture')
  await expect(page.getByText(/Couldn’t detect the source/)).toBeVisible()
  available = true
  await page.getByRole('button',{name:'Open',exact:true}).click()
  await expect(page.getByText('// detected from the link')).toBeVisible()
})
