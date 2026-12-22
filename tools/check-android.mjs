import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import assert from 'node:assert/strict'

const config = JSON.parse(readFileSync('hosts/android/tauri.conf.json', 'utf8'))
assert.equal(config.identifier, 'cloud.gitwide.ampverse.v2')
assert.equal(config.app.windows[0].url, 'dev/engines')
for (const edition of ['lite', 'full']) {
  const tree = execFileSync('cargo', [
    'tree', '--locked', '-p', 'amp-android', '--target', 'aarch64-linux-android',
    '--no-default-features', '--features', edition, '-e', 'normal,build', '--prefix', 'none'
  ], { encoding: 'utf8' })
  const packages = new Set(tree.split(/\r?\n/).map(line => line.split(' ')[0]))
  for (const dep of ['tauri','amp-common','amp-player','amp-ui','amp-library','amp-playlists','amp-stems']) {
    assert(packages.has(dep), edition + ' missing ' + dep)
  }
  for (const name of ['amp-cast','amp-remote','amp-genius','amp-server-engine','amp-dj','amp-dj-ai']) {
    assert.equal(packages.has(name), edition === 'full', edition + ' ' + name)
  }
  for (const name of ['amp-downloader','amp-lab','amp-podcasts','amp-genius-quick','amp-genius-deep','rusty-chromaprint','amp-discord','amp-addons','amp-companion']) {
    assert(!packages.has(name), edition + ' must omit ' + name)
  }
  console.log(edition, 'Android dependency checks passed')
}
