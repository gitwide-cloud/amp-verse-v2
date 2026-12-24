import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { createReadStream, existsSync, lstatSync, readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'

const runners = new Map([
  ['windows-x64', 'windows-latest'],
  ['linux-x64', 'ubuntu-latest'],
  ['linux-arm64', 'ubuntu-24.04-arm'],
])

export function appVersion(tag) {
  assert(/^v[0-9]+\.[0-9]+\.[0-9]+(?:-[a-zA-Z0-9]+(?:\.[a-zA-Z0-9]+)*)?$/.test(tag), 'Invalid app release tag')
  return tag.slice(1)
}

export function serverName(tag) {
  return 'AMP-Verse-Server-v' + appVersion(tag) + '-x64-setup.exe'
}

// Keep this separate from .ampaddon archives. Older clients ignore this field.
export async function serverEntry(tag, folder) {
  const version = appVersion(tag)
  const name = serverName(tag)
  const file = join(folder, name)
  const stat = lstatSync(file)
  assert(stat.isFile() && stat.size > 0 && stat.size <= 512 * 1024 * 1024, 'Invalid Windows Server installer')
  const hash = createHash('sha256')
  for await (const chunk of createReadStream(file)) hash.update(chunk)
  const url = 'https://github.com/gitwide-cloud/amp-verse-v2/releases/download/' + tag + '/' + name
  return { id: 'server', name: 'Server', version, icon_letter: 'S', min_app: '2.0.0',
    provides: ['server'], permissions: ['net.lan', 'files', 'library.read'], size: stat.size,
    platforms: { 'windows-x64': { url, sha256: hash.digest('hex') } } }
}

export function discover(root, tag = process.env.AMP_RELEASE_TAG) {
  const jobs = []
  for (const id of readdirSync(root).sort()) {
    const folder = join(root, id)
    if (!lstatSync(folder).isDirectory()) continue
    const file = join(folder, 'addon.json')
    if (!existsSync(file)) continue
    assert(lstatSync(file).isFile(), 'Expected a regular manifest')
    const manifest = JSON.parse(readFileSync(file, 'utf8'))
    const { entry } = manifest
    const version = tag ? appVersion(tag) : manifest.version
    assert.equal(manifest.id, id)
    assert(/^[a-z][a-z0-9]{0,31}$/.test(id), 'Invalid catalog ID')
    assert(typeof version === 'string' && /^\d+\.\d+\.\d+(?:[-+][a-zA-Z0-9.+-]+)?$/.test(version), 'Invalid package version')
    assert(Object.keys(entry).length, 'Missing platform entry')
    for (const platform of Object.keys(entry).sort()) {
      const runner = runners.get(platform)
      assert(runner, 'Unsupported platform')
      const name = id + '-' + version + '-' + platform + '.ampaddon'
      jobs.push({ id, version, platform, runner, name })
    }
  }
  return jobs
}

// Only build the unsigned index from checked artifacts. Signing is a separate release step.
export async function assemble(root, artifacts, cli) {
  const entries = new Map()
  const jobs = discover(root)
  assert(jobs.length, 'Refusing to publish an empty catalog')
  assert.deepEqual(readdirSync(artifacts).sort(), jobs.map(j => j.name).sort(), 'Unexpected or missing package')
  for (const { id, version, platform, name } of jobs) {
    const file = join(artifacts, name)
    const stat = lstatSync(file)
    assert(stat.isFile(), 'Expected a regular package')
    const checked = JSON.parse(execFileSync(cli, ['check', file, '--catalog-id', id], { encoding: 'utf8' }))
    const source = JSON.parse(readFileSync(join(root, id, 'addon.json'), 'utf8'))
    assert.deepEqual(checked.entry, { [platform]: source.entry[platform] })
    const metadata = { id, version, name: source.name, min_app: source.min_app,
      provides: source.provides, permissions: source.permissions.map(p => p.name) }
    if (source.icon_letter != null) metadata.icon_letter = source.icon_letter
    if (checked.icon_letter === null) delete checked.icon_letter
    delete checked.entry
    assert.deepEqual(checked, metadata, 'Package differs from the release manifest')
    if (typeof source.notes === 'string') metadata.notes = source.notes
    const hash = createHash('sha256')
    for await (const chunk of createReadStream(file)) hash.update(chunk)
    const entry = entries.get(id) ?? { ...metadata, size: 0, platforms: {} }
    entry.size = Math.max(entry.size, stat.size)
    const url = 'https://github.com/gitwide-cloud/amp-verse-v2/releases/download/addon-' + id + '-v' + version + '/' + name
    entry.platforms[platform] = { url, sha256: hash.digest('hex') }
    entries.set(id, entry)
  }
  return { schema: 1, generated: new Date().toISOString(), addons: [...entries.values()] }
}

if (import.meta.main) {
  const [, , action, root, artifacts, cli] = process.argv
  if (action === 'matrix') console.log(JSON.stringify({ include: discover(root) }))
  else if (action === 'index') {
    const catalog = await assemble(root, artifacts, cli)
    if (process.env.AMP_RELEASE_TAG) catalog.windows_server = await serverEntry(process.env.AMP_RELEASE_TAG, process.argv[6])
    console.log(JSON.stringify(catalog))
  }
  else throw new Error('Use matrix <sources> or index <sources> <artifacts> <amp-addon>')
}
