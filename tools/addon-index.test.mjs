import { manualManifest } from './addon-test.mjs'
import { signAndUpload } from './addon-sign.mjs'
import { upload } from './addon-publish.mjs'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import test from 'node:test'
import { stage as stagePackage } from './addon-stage.mjs'
import { build as buildNative } from './addon-build.mjs'
import { assemble, discover, serverEntry, serverName } from './addon-index.mjs'

test('manual ZIP drops only the official bridge and retains required dependencies', () => {
  const shelf = JSON.parse(readFileSync('addons/bookshelf/addon.json'))
  const manual = manualManifest(shelf)
  assert.equal(manual.id, 'community.ampverse.bookshelf')
  assert.deepEqual(manual.uses, { player: '*', server: '*' })
  assert.deepEqual(manual.permissions, shelf.permissions.filter(p => p.name !== 'podcasts.transcript'))
  assert.equal(shelf.id, 'bookshelf')
  assert.equal(shelf.uses.podcasts, '*')
  assert(shelf.permissions.some(p => p.name === 'podcasts.transcript'))

  const lab = JSON.parse(readFileSync('addons/lab/addon.json'))
  lab.uses.bookshelf = '*'
  lab.permissions.push({ name: 'bookshelf.create', why: 'Make books' })
  const testLab = manualManifest(lab)
  assert.equal(testLab.uses.library, '*')
  assert(!('bookshelf' in testLab.uses))
  assert(!testLab.permissions.some(p => p.name === 'bookshelf.create'))
  const other = manualManifest({ ...shelf, id: 'other' })
  assert.deepEqual(other.uses, shelf.uses)
  assert.deepEqual(other.permissions, shelf.permissions)
})

test('release stamp and installer come from the same application tag', async t => {
  const tag = 'v2.0.0-alpha.35'
  const root = mkdtempSync(join(tmpdir(), 'amp-release-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const jobs = discover('addons', tag)
  assert(jobs.length > 0 && jobs.every(j => j.version === tag.slice(1) && j.name.includes(tag.slice(1))))
  assert.throws(() => discover('addons', '../bad'), /Invalid app release/)
  assert.equal(serverName(tag), 'AMP-Verse-Server-v2.0.0-alpha.35-x64-setup.exe')
  await assert.rejects(serverEntry(tag, root))
  const bytes = 'synthetic installer'
  writeFileSync(join(root, serverName(tag)), bytes)
  const entry = await serverEntry(tag, root)
  const { id, platform } = jobs[0]
  const staged = join(root, 'staged')
  const previous = process.env.AMP_RELEASE_TAG
  try {
    process.env.AMP_RELEASE_TAG = tag
    stagePackage('addons', id, platform, join(root, serverName(tag)), staged)
    assert.equal(JSON.parse(readFileSync(join(staged, 'addon.json'))).version, entry.version)
  } finally {
    if (previous === undefined) delete process.env.AMP_RELEASE_TAG
    else process.env.AMP_RELEASE_TAG = previous
  }
  assert.equal(entry.version, jobs[0].version)
  assert.equal(entry.size, bytes.length)
  assert.deepEqual(Object.keys(entry.platforms), ['windows-x64'])
  assert.equal(entry.platforms['windows-x64'].sha256, createHash('sha256').update(bytes).digest('hex'))
})

test('catalog is assembled from complete checked platform packages', async t => {
  const root = mkdtempSync(join(tmpdir(), 'amp-index-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const cli = resolve(process.env.AMP_ADDON_CLI)
  const run = (...args) => execFileSync(cli, args, { cwd: root })
  const src = join(root, 'sources')
  const output = join(root, 'output')
  mkdirSync(src)
  mkdirSync(output)
  assert.deepEqual(discover(src), [])
  await assert.rejects(assemble(src, output, cli), /empty catalog/)
  run('new', 'community.demo.sample', '--kind', 'engine')
  const stage = join(root, 'community.demo.sample', 'package')
  const manifest = join(stage, 'addon.json')
  const data = JSON.parse(readFileSync(manifest))
  // Use a single-binary fixture. The Lab package job builds and exercises the voice worker separately.
  data.id = 'cast'
  data.icon_letter = 'LY'
  data.notes = 'New filters'
  const [platform, exe] = Object.entries(data.entry)[0]
  writeFileSync(join(stage, exe), 'inert test fixture')
  writeFileSync(manifest, JSON.stringify(data))
  cpSync(stage, join(src, 'cast'), { recursive: true })
  writeFileSync(join(src, 'cast', 'Cargo.toml'), 'source only')
  const source = join(src, 'cast', 'addon.json')
  writeFileSync(source, JSON.stringify(data))
  const [job] = discover(src)
  assert.equal(job.platform, platform)
  await assert.rejects(assemble(src, output, cli), /missing package/)
  const archive = join(output, job.name)
  const dest = join(root, 'package')
  const build = () => stagePackage(src, 'cast', platform, join(stage, exe), dest)
  writeFileSync(source, JSON.stringify({ ...data, entry: { [platform]: 'bin/' + platform + '/../../escape' } }))
  assert.throws(build, /Invalid binary path/)
  assert(!existsSync(dest))
  writeFileSync(source, JSON.stringify(data))
  build()
  assert(!existsSync(join(dest, 'Cargo.toml')))
  assert.throws(build, /EEXIST/)
  run('pack', dest, '--out', archive, '--catalog-id', 'cast')
  const { addons: [entry] } = await assemble(src, output, cli)
  assert.equal(entry.icon_letter, 'LY')
  assert.equal(entry.notes, data.notes)
  assert.equal(entry.size, readFileSync(archive).length)
  assert.equal(entry.platforms[platform].sha256, createHash('sha256').update(readFileSync(archive)).digest('hex'))
  assert(entry.platforms[platform].url.endsWith('/addon-cast-v' + data.version + '/' + job.name))
  const folder = join(src, 'cast')
  writeFileSync(join(folder, 'Cargo.toml'), '[workspace]\n[package]\nname="cast"\nversion="1.0.0"\nedition="2024"\n')
  mkdirSync(join(folder, 'src'))
  writeFileSync(join(folder, 'src/main.rs'), 'fn main() {}')
  execFileSync('cargo', ['generate-lockfile', '--offline'], { cwd: folder })
  execFileSync(cli, ['publish', folder, '--out', root])
  assert(existsSync(join(root, job.name)))
  assert.throws(() => buildNative(folder, cli, root), /EEXIST/)
  data.permissions = [{ name: 'player.read', why: 'Test' }]
  writeFileSync(source, JSON.stringify(data))
  await assert.rejects(assemble(src, output, cli), /differs/)
  data.entry = { 'linux-arm64': 'bin/linux-arm64/test', 'windows-x64': 'bin/windows-x64/test.exe', 'linux-x64': 'bin/linux-x64/test' }
  writeFileSync(source, JSON.stringify(data))
  assert.equal(discover(src).length, 3)
})

test('release creation pins the source and later uploads never clobber assets', () => {
  const job = { id: 'lab', version: '2.0.0', name: 'lab-2.0.0-linux-x64.ampaddon' }
  const releases = []
  let command
  const gh = (...args) => {
    if (args[1] === 'list') return JSON.stringify(releases)
    command = args
  }
  upload(job, job.name, 'fixture', gh)
  assert.deepEqual(command.slice(0, 4), ['release', 'create', 'addon-lab-v2.0.0', job.name])
  assert.equal(command[command.indexOf('--target') + 1], 'fixture')
  releases.push({ tagName: 'addon-lab-v2.0.0' })
  upload(job, job.name, 'fixture', gh)
  assert.equal(command[1], 'upload')
  assert(!command.includes('--clobber'))
  assert.throws(() => upload(job, 'different.ampaddon', 'fixture', gh))
})

test('catalog publication requires a verified signature before any GitHub operation', () => {
  const calls = []
  const run = (...args) => { calls.push(args); return '[]' }
  const publish = fn => signAndUpload('index.json', 'key-path', 'index.pub', fn)
  assert.throws(() => publish((...args) => {
    if (args[1] === '-V') throw Error('verification failed')
    return run(...args)
  }), /verification failed/)
  assert.equal(calls.length, 1)
  calls.length = 0
  publish(run)
  assert.deepEqual(calls.map(args => args[0] === 'gh' ? args[2] : args[1]), ['-S', '-V', 'list', 'create'])
  assert(calls[3].includes('index.json.minisig'))
  calls.length = 0
  publish((...args) => { run(...args); return '[{"tagName":"addon-index"}]' })
  assert.equal(calls[3][2], 'upload')
  assert(calls[3].includes('addon-capabilities.json'))
})
