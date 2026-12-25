import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { constants, copyFileSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, dirname, join, resolve } from 'node:path'
import { testPackage } from './addon-test.mjs'
import { discover } from './addon-index.mjs'
import { stage } from './addon-stage.mjs'

// Build only trusted repository sources. Imported packages never enter this path.
export function build(source, cli, output) {
  const folder = resolve(source)
  const id = basename(folder)
  const platform = (process.platform === 'win32' ? 'windows' : process.platform) + '-' + process.arch
  const job = discover(dirname(folder)).find(j => j.id === id && j.platform === platform)
  assert(job, 'No declared package for this host')
  const work = mkdtempSync(join(tmpdir(), 'amp-build-'))
  try {
    const target = join(work, 'target')
    execFileSync('cargo', ['build', '--locked', '--release', '--bin', id, '--target-dir', target], {
      cwd: folder, stdio: 'inherit',
    })
    const binary = join(target, 'release', id + (process.platform === 'win32' ? '.exe' : ''))
    const dest = join(work, 'stage')
    stage(dirname(folder), id, platform, binary, dest)
    if (id === 'lab') {
      execFileSync(process.execPath, [join(import.meta.dirname, 'narrator', 'build.mjs'), work, dest, platform],
        { stdio: 'inherit' })
    }
    const archive = join(work, job.name)
    execFileSync(cli, ['pack', dest, '--out', archive, '--catalog-id', id], { stdio: 'inherit' })
    execFileSync(cli, ['check', archive, '--catalog-id', id], { stdio: 'inherit' })
    if (process.env.AMP_TEST_ADDON_DIR) testPackage(id, binary, cli, process.env.AMP_TEST_ADDON_DIR)
    const file = join(output, job.name)
    copyFileSync(archive, file, constants.COPYFILE_EXCL)
    return file
  } finally {
    rmSync(work, { recursive: true, force: true })
  }
}

if (import.meta.main) console.log(build(...process.argv.slice(2)))
