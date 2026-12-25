// Build-time only. Provider processes use the isolated runtime next to Downloader.
import { createHash } from 'node:crypto'
import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdirSync, readFileSync, writeFileSync, unlinkSync } from 'node:fs'
import { join } from 'node:path'
import assert from 'node:assert/strict'

const url = 'https://www.python.org/ftp/python/3.13.17/python-3.13.17-embed-amd64.zip'
const digest = '9e35319bffedab8b36ad44d8f377cb4f1733bcec257a0b6d04d94f01486ddb38'

export function stagePython(dest, platform) {
  assert.equal(platform, 'windows-x64')
  const bin = join(dest, 'bin', platform)
  const runtime = join(bin, 'runtime', 'python')
  const system = join(process.env.SystemRoot, 'System32')
  const archive = execFileSync(join(system, 'curl.exe'),
    ['--fail', '--silent', '--show-error', '--max-time', '180', '--retry', '2', url],
    { maxBuffer: 16 * 1024 * 1024, windowsHide: true })
  assert.equal(createHash('sha256').update(archive).digest('hex'), digest, 'Unexpected CPython archive')
  mkdirSync(runtime, { recursive: true })
  const zip = join(runtime, 'runtime.zip')
  writeFileSync(zip, archive, { flag: 'wx' })
  try {
    execFileSync(join(system, 'tar.exe'), ['-xf', 'runtime.zip'], { cwd: runtime, windowsHide: true })
  } finally {
    unlinkSync(zip)
  }
  const license = join(runtime, 'LICENSE.txt')
  assert(readFileSync(license, 'utf8').includes('PYTHON SOFTWARE FOUNDATION'))
  mkdirSync(join(dest, 'LICENSES'), { recursive: true })
  copyFileSync(license, join(dest, 'LICENSES', 'Python.txt'))
  const reply = execFileSync(join(runtime, 'python.exe'), ['-I', '-c',
    'import sys,json,ssl,sqlite3,wave; print(json.dumps([sys.flags.isolated,*sys.version_info[:3]]))'],
    { env: {}, windowsHide: true, timeout: 30000 })
  assert.deepEqual(JSON.parse(reply), [1,3,13,17])
}
