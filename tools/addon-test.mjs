import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { stage } from './addon-stage.mjs'

// Only trusted workspace builds enter this test. Never run a downloaded ZIP here.
const probes = {
  lab: ['projects', Array.isArray],
  cast: ['outputs', rows => rows.some(row => row.kind === 'obs')],
  dj: ['ai.plan', plan => plan.running === false],
  remote: ['control_status', status => status.on === false],
  bookshelf: ['list', Array.isArray],
  podcasts: ['list', Array.isArray],
  downloader: ['providers', Array.isArray],
}

export function testPackage(id, binary, cli, destination) {
  const platform = (process.platform === 'win32' ? 'windows' : process.platform) + '-' + process.arch
  const work = mkdtempSync(join(tmpdir(), 'amp-package-'))
  try {
    const folder = join(work, 'stage')
    stage('addons', id, platform, binary, folder)
    const path = join(folder, 'addon.json')
    const manifest = JSON.parse(readFileSync(path))
    manifest.id = 'community.ampverse.' + id
    manifest.name += ' (standalone test)'
    manifest.publisher.name = 'AMP Verse test build (manual import)'
    writeFileSync(path, JSON.stringify(manifest))
    const zip = resolve(destination, manifest.id + '-v' + manifest.version + '-' + platform + '.ampaddon')
    const run = (...args) => execFileSync(cli, args, { encoding: 'utf8', timeout: 120000,
      env: { ...process.env, AMP_DEVICE_CONFIG_DIR: join(work, 'profile') } })
    run('pack', folder, '--out', zip)
    run('check', zip)
    const [method, validate] = probes[id]
    const response = JSON.parse(run('run', zip, '--fake-core', '--call', method, '{}'))
    assert(validate(response), id + ' unexpected reply to ' + method)
    console.log(id, method, 'passed')
  } finally {
    rmSync(work, { recursive: true, force: true })
  }
}

if (import.meta.main) testPackage(...process.argv.slice(2))
