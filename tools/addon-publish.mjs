import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, join, resolve } from 'node:path'
import { build } from './addon-build.mjs'
import { discover } from './addon-index.mjs'

const repo = 'gitwide-cloud/amp-verse-v2'

export function upload(job, file, sha, gh) {
  assert.equal(basename(file), job.name)
  const tag = 'addon-' + job.id + '-v' + job.version
  const release = gh('release', 'list', '--repo', repo, '--limit', '1000', '--json', 'tagName')
  if (JSON.parse(release).some(r => r.tagName === tag)) {
    // Never replace an asset referenced by a signed catalog.
    gh('release', 'upload', tag, file, '--repo', repo)
  } else {
    gh('release', 'create', tag, file, '--repo', repo, '--target', sha,
      '--title', tag, '--notes', 'Official AMP Verse add-on package.', '--latest=false')
  }
}

if (import.meta.main) {
  const [, , source, cli] = process.argv
  const id = basename(source)
  assert.equal(resolve(source), resolve('addons', id))
  const git = (...args) => execFileSync('git', args, { encoding: 'utf8' }).trim()
  const sha = git('rev-parse', 'HEAD')
  assert.equal(git('status', '--porcelain'), '', 'Publish from a clean checkout')
  git('ls-files', '--error-unmatch', '--', 'addons/' + id + '/addon.json')
  const checkAssets = () => assert.equal(
    git('ls-files', '--others', '--ignored', '--exclude-standard', '--',
      ...['assets', 'web', 'LICENSES', 'icon.png', 'README.md'].map(name => 'addons/' + id + '/' + name)),
    '', 'Remove ignored files from package inputs')
  checkAssets()
  const dir = mkdtempSync(join(tmpdir(), 'amp-publish-'))
  try {
    const file = build(source, cli, dir)
    const job = discover('addons').find(j => j.name === basename(file))
    assert.equal(git('rev-parse', 'HEAD'), sha)
    assert.equal(git('status', '--porcelain'), '', 'Build changed the checkout')
    checkAssets()
    upload(job, file, sha, (...args) => execFileSync('gh', args, { encoding: 'utf8' }))
    console.log('Uploaded', job.name)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}
