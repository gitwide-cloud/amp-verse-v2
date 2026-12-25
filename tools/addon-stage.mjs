import { stagePython } from './downloader-python.mjs'
import assert from 'node:assert/strict'
import { copyFileSync, cpSync, existsSync, lstatSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { discover } from './addon-index.mjs'

export function stage(root, id, platform, binary, dest) {
  const job = discover(root).find(job => job.id === id && job.platform === platform)
  assert(job, 'Undeclared build')
  const source = join(root, id)
  const manifest = JSON.parse(readFileSync(join(source, 'addon.json'), 'utf8'))
  const entry = manifest.entry[platform]
  assert(typeof entry === 'string' && entry.startsWith('bin/' + platform + '/') &&
    /^[a-zA-Z0-9][a-zA-Z0-9_.-]*$/.test(entry.slice(('bin/' + platform + '/').length)), 'Invalid binary path')
  assert(lstatSync(binary).isFile(), 'Expected a regular binary')
  mkdirSync(dest)
  for (const name of ['README.md', 'icon.png', 'LICENSES', 'web', 'assets']) {
    const file = join(source, name)
    if (existsSync(file)) cpSync(file, join(dest, name), {
      recursive: true,
      filter(path) {
        const stat = lstatSync(path)
        assert(stat.isFile() || stat.isDirectory(), 'Unexpected link or special file')
        return true
      },
    })
  }
  mkdirSync(join(dest, 'bin', platform), { recursive: true })
  copyFileSync(binary, join(dest, entry))
  if (id === 'downloader' && platform === 'windows-x64') stagePython(dest, platform)
  writeFileSync(join(dest, 'addon.json'), JSON.stringify({ ...manifest, version: job.version, entry: { [platform]: entry } }))
}

if (import.meta.main) stage(...process.argv.slice(2))
