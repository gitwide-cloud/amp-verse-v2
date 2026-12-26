import { readFileSync } from 'node:fs'
import { execFileSync } from 'node:child_process'
import assert from 'node:assert/strict'

const files = execFileSync('git', ['ls-files', '-z', '--', 'crates', 'hosts', 'addons'], {
  encoding: 'utf8', maxBuffer: 8 * 1024 * 1024
}).split('\0').filter(file => file.endsWith('.rs'))
for (const file of files) {
  const source = readFileSync(file, 'utf8')
  if (file === 'crates/amp-process/src/lib.rs') {
    assert.match(source, /Command::new\(program\);\s*hidden\(&mut cmd\);/)
  } else {
    assert.doesNotMatch(source, /\bCommand\s*::\s*new\s*\(/, file + ' must use amp_process::command')
  }
}

// Tauri checks its ACL before the desktop command handler runs.
const capabilities = JSON.parse(readFileSync('hosts/desktop/tauri.conf.json', 'utf8')).app.security.capabilities
const permissions = readFileSync('hosts/desktop/permissions/main.toml', 'utf8').split('[[permission]]').slice(1)
const bridge = readFileSync('hosts/tauri_bridge.rs', 'utf8').split('let main:')[1].split('];')[0]
for (const command of ['pick_source', 'pick_folder', 'deliver_download']) {
  assert.ok(bridge.includes(command), command + ' missing from desktop handler')
  const grants = permissions.filter(p => JSON.parse(p.match(/commands\.allow\s*=\s*(\[[^\]]+\])/)[1]).includes(command))
  assert.equal(grants.length, 1, command + ' needs one desktop permission')
  const id = grants[0].match(/identifier\s*=\s*"([^"]+)"/)[1]
  const targets = capabilities.filter(c => c.permissions.includes(id))
  assert.deepEqual(targets.map(c => [c.windows, c.remote]), [[['main'], undefined]], command + ' must be local to main')
}
