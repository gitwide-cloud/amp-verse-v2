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
