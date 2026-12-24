import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { assemble, discover, serverEntry, serverName } from './addon-index.mjs'

const repo = 'gitwide-cloud/amp-verse-v2'

export function signAndUpload(index, key, publicKey, run) {
  const signature = index + '.minisig'
  run('minisign', '-S', '-s', key, '-m', index, '-x', signature)
  run('minisign', '-V', '-p', publicKey, '-m', index, '-x', signature)
  const releases = JSON.parse(run('gh', 'release', 'list', '--repo', repo, '--limit', '1000', '--json', 'tagName'))
  const files = [index, signature, 'ADDON_BUILDER.md', 'addon-capabilities.json']
  if (releases.some(r => r.tagName === 'addon-index')) {
    run('gh', 'release', 'upload', 'addon-index', ...files, '--repo', repo, '--clobber')
  } else {
    run('gh', 'release', 'create', 'addon-index', ...files, '--repo', repo, '--latest=false',
      '--title', 'AMP Verse add-on catalog', '--notes', 'Signed catalog and add-on development guide.')
  }
}

if (import.meta.main) {
  const [, , key, cli] = process.argv
  const publicKey = 'addons/index.pub'
  assert(!readFileSync(publicKey, 'utf8').includes('placeholder'), 'Configure the catalog public key first')
  const run = (tool, ...args) => execFileSync(tool, args, {
    encoding: 'utf8', stdio: ['inherit', 'pipe', 'inherit'],
  })
  assert.equal(run('git', 'status', '--porcelain').trim(), '', 'Use a clean checkout')
  const work = mkdtempSync(join(tmpdir(), 'amp-index-'))
  try {
    const packages = join(work, 'packages')
    mkdirSync(packages)
    for (const { id, version, name } of discover('addons')) {
      run('gh', 'release', 'download', 'addon-' + id + '-v' + version,
        '--repo', repo, '--pattern', name, '--dir', packages)
    }
    const catalog = await assemble('addons', packages, cli)
    const tag = process.env.AMP_RELEASE_TAG
    if (tag) {
      run('gh', 'release', 'download', tag, '--repo', repo, '--pattern', serverName(tag), '--dir', work)
      catalog.windows_server = await serverEntry(tag, work)
    }
    const index = join(work, 'index.json')
    const bytes = JSON.stringify(catalog) + '\n'
    assert(Buffer.byteLength(bytes) <= 2 * 1024 * 1024, 'Catalog exceeds host limit')
    writeFileSync(index, bytes)
    signAndUpload(index, key, publicKey, run)
  } finally {
    rmSync(work, { recursive: true, force: true })
  }
}
