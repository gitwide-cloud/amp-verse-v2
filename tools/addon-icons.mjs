// Renders launcher icons for the official add-ons: their letter and the AMP bolt (ui/kit/src/addon-mark.ts).
// Usage: node --experimental-strip-types tools/addon-icons.mjs [outDir] [saira-italic.woff2]
// Writes <outDir>/<id>/mipmap-<dpi>/ic_launcher{,_round,_foreground}.png and <id>/icon.svg, <id>/icon-512.png.
import { mkdirSync, writeFileSync, readFileSync, existsSync } from 'node:fs'
import { join } from 'node:path'
import { addonIconSvg, LAUNCHER, OFFICIAL_LETTERS } from '../ui/kit/src/addon-mark.ts'
const { chromium } = await import(process.env.PW_MODULE ?? 'playwright')

const out = process.argv[2] ?? 'hosts/android/addon-res'
const fontFile = process.argv[3]
const font = fontFile && existsSync(fontFile)
  ? `@font-face{font-family:Saira;font-style:italic;font-weight:100 900;src:url(data:font/woff2;base64,${readFileSync(fontFile).toString('base64')}) format('woff2')}`
  : ''
const dpis = { mdpi: 48, hdpi: 72, xhdpi: 96, xxhdpi: 144, xxxhdpi: 192 }
const browser = await chromium.launch(process.env.PW_CHROME ? { executablePath: process.env.PW_CHROME } : {})
const page = await browser.newPage()
async function shot(svg, px, file, round = false, inset = 0) {
  await page.setViewportSize({ width: px, height: px })
  await page.setContent(`<style>${font}html,body{margin:0;background:transparent}div{width:${px}px;height:${px}px;${round ? 'border-radius:50%;overflow:hidden;' : ''}padding:${inset}px;box-sizing:border-box}svg{width:100%;height:100%;display:block}</style><div>${svg}</div>`)
  await page.evaluate(() => document.fonts.ready)
  await page.screenshot({ path: file, omitBackground: true })
}
for (const [id, letter] of Object.entries(OFFICIAL_LETTERS)) {
  const svg = addonIconSvg(letter, LAUNCHER, { glow: true, id })
  mkdirSync(join(out, id), { recursive: true })
  writeFileSync(join(out, id, 'icon.svg'), svg)
  await shot(svg, 512, join(out, id, 'icon-512.png'))
  for (const [dpi, px] of Object.entries(dpis)) {
    const dir = join(out, id, `mipmap-${dpi}`); mkdirSync(dir, { recursive: true })
    await shot(svg, px, join(dir, 'ic_launcher.png'))
    await shot(svg, px, join(dir, 'ic_launcher_round.png'), true)
    // Adaptive foreground: 108dp canvas with the 72dp-safe tile in the middle.
    const fg = Math.round(px * 108 / 48)
    await shot(svg, fg, join(dir, 'ic_launcher_foreground.png'), false, Math.round(fg * 15 / 108))
  }
}
await browser.close()
console.log(`icons for ${Object.keys(OFFICIAL_LETTERS).length} add-ons in ${out}`)
