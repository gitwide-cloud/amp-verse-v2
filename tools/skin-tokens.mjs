import { writeFileSync } from 'node:fs'
import { TOKENS } from '../ui/kit/src/skin-contract.ts'

const names = TOKENS.map(t => t.name).sort()
if (!names.length || new Set(names).size !== names.length || names.some(n => !/^--amp-[a-z0-9-]+$/.test(n))) {
  throw new Error('Check skin token names in the kit contract')
}
writeFileSync(new URL('../ui/api/skin-tokens.txt', import.meta.url), names.join('\n') + '\n')
