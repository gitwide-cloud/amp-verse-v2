import { identity, readKey } from './client.js'

try {
  console.log(JSON.stringify(identity(await readKey(process.argv[2]))))
} catch {
  console.error('Supply an absolute path to a private Ed25519 PEM file with restricted permissions.')
  process.exitCode = 1
}
