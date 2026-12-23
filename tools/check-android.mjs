import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import assert from 'node:assert/strict'

const config = JSON.parse(readFileSync('hosts/android/tauri.conf.json', 'utf8'))
const cargoVersion = readFileSync('hosts/android/Cargo.toml', 'utf8').match(/^version = "([^"]+)"/m)[1]
assert.equal(config.version, cargoVersion)
assert.equal(config.identifier, 'cloud.gitwide.ampverse.v2')
assert.equal(config.app.windows[0].url, 'index.html')
const editions = JSON.parse(readFileSync('hosts/android/editions.json', 'utf8'))
for (const edition of ['lite', 'full']) {
  const tree = execFileSync('cargo', [
    'tree', '--locked', '-p', 'amp-android', '--target', 'aarch64-linux-android',
    '--no-default-features', '--features', edition, '-e', 'normal,build', '--prefix', 'none'
  ], { encoding: 'utf8' })
  const packages = new Set(tree.split(/\r?\n/).map(line => line.split(' ')[0]))
  for (const dep of ['tauri','amp-updater','amp-common','amp-player','amp-ui','amp-library','amp-playlists','amp-stems','amp-genius','amp-server-engine']) {
    assert(packages.has(dep), edition + ' missing ' + dep)
  }
  const bundled = [...editions[edition].modules, ...editions[edition].addons]
  assert.deepEqual(bundled, edition === 'full' ? ['player', 'library', 'cast', 'remote', 'podcasts'] : ['player', 'library'])
  for (const id of editions.addon_apks) {
    assert.equal(packages.has('amp-' + id), bundled.includes(id), edition + ' ' + id)
  }
  for (const name of ['amp-dj-ai','amp-dj','amp-downloader','amp-lab','amp-genius-quick','amp-genius-deep','rusty-chromaprint','amp-discord','amp-addons','amp-companion']) {
    assert(!packages.has(name), edition + ' must omit ' + name)
  }
  console.log(edition, 'Android dependency checks passed')
}
