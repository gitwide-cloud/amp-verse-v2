// Runs only at official Lab package build time. No user input or documents.
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import assets from './assets.json' with { type: 'json' }

const hash = data => createHash('sha256').update(data).digest('hex')
async function load({url, sha256}) {
  const urls = [url]
  if (url.startsWith('https://raw.githubusercontent.com/')) {
    urls.push(url.replace(/^https:\/\/raw.githubusercontent.com\/([^/]+\/[^/]+)\/([^/]+)\//,
      'https://cdn.jsdelivr.net/gh/$1@$2/'))
  }
  for (const source of urls) {
    const r = await fetch(source, { signal: AbortSignal.timeout(120000) })
    if (!r.ok) continue
    const bytes = Buffer.from(await r.arrayBuffer())
    assert.equal(hash(bytes), sha256, 'Unexpected narration asset contents')
    return bytes
  }
  throw new Error('Required narration package asset is unavailable')
}

function lexicon(dict, vocab){
  const map=Object.create(null)
  for (const [key,entry] of Object.entries(dict)){
    if(!/^[a-z']+$/.test(key)) continue
    const text=typeof entry==='string'?entry:entry?.DEFAULT
    if(!text)continue
    const ids=[...text].map(c=>vocab[c]).filter(Number.isInteger)
    if(ids.length)map[key]=ids
  }
  for(const c of '.,!?;:')map[c]=[vocab[c]]
  for(const c of 'abcdefghijklmnopqrstuvwxyz')if(!map[c])map[c]=[...dict[c.toUpperCase()]].map(s=>vocab[s]).filter(Number.isInteger)
  for(const [i,key] of 'zero one two three four five six seven eight nine'.split(' ').entries())map[i]=map[key]
  return map
}

// Expose the encoder's existing token-duration vector without modifying the weights.
// GraphProto.value_info (13) becomes GraphProto.output (12) for this one tensor.
// Both the input and transformed bytes are pinned for this specific model revision.
function exposeDurations(model) {
  const at = model.lastIndexOf('/encoder/Gather_output_0') - 4
  assert.equal(model[at], 0x6a)
  model[at] = 0x62
  assert.equal(hash(model), 'a7eeb7da624e7bc65cd0e726df2fe43300a29478c48d07f851568e972576a06c')
  return model
}

function smoke(folder, exe) {
  const text = 'This is a short test of the new audio book reader.'
  const input = Buffer.from(JSON.stringify({ voice: 'af_heart', rate: 24000, speed: 1, text }))
  const len = Buffer.alloc(4)
  len.writeUInt32LE(input.length)
  const data = execFileSync(exe, [], {
    cwd: folder, env: {}, input: Buffer.concat([len, input]), timeout: 60000,
  })
  const offset = 4 + data.readUInt32LE()
  const { frames, words, last } = JSON.parse(data.subarray(4, offset))
  assert(last && frames > 24000 && frames < 240000)
  assert.deepEqual(words.map(w => w.w), text.split(' '))
  assert(words.every(({frame},i) => frame >= 0 && frame < frames && (!i || frame > words[i-1].frame)))
  assert.equal(data.length - offset, frames * 2)
  assert(data.subarray(offset).some(byte => byte !== 0))
}

async function build(work, stage, platform) {
  const windows = platform === 'windows-x64'
  assert(windows || platform === 'linux-x64')
  const archive = windows ? 'win.zip' : 'linux.zip'
  const tmp = join(work, 'narrator')
  const out = join(stage, 'bin', platform)
  const notices = join(stage, 'LICENSES', 'narration')
  mkdirSync(tmp)
  mkdirSync(notices, {recursive:true})
  for (const [name, spec] of Object.entries(assets)) {
    if (name.endsWith('.zip') && name !== archive) continue
    const data = await load(spec)
    if (name === 'kokoro.onnx') writeFileSync(join(out,name), exposeDurations(data))
    else if (name === 'af_heart.bin') writeFileSync(join(out,name), data)
    else writeFileSync(join(name.endsWith('.txt') ? notices : tmp,name), data)
  }
  const read = name => JSON.parse(readFileSync(join(tmp,name)))
  const dict = lexicon(read('us_gold.json'),read('tokenizer.json').model.vocab)
  writeFileSync(join(out,'lexicon.json'), JSON.stringify(dict))
  const library = windows ? 'onnxruntime.dll' : 'libonnxruntime.so.1.22.1'
  const path = 'onnxruntime/capi/' + library
  // Git Bash may put GNU tar first on PATH. CMake's libarchive reads ZIP wheels.
  if (windows) execFileSync('cmake', ['-E', 'tar', 'xf', archive, '--', path], { cwd: tmp })
  else execFileSync('unzip',['-q',archive,path],{cwd:tmp})
  copyFileSync(join(tmp,path), join(out,windows ? library : 'libonnxruntime.so'))
  const cmake = args => execFileSync('cmake', args, {cwd:tmp,stdio:'inherit'})
  cmake(['-S',import.meta.dirname,'-B','build','-DASSETS='+tmp,'-DCMAKE_BUILD_TYPE=Release'])
  cmake(['--build','build','--config','Release'])
  cmake(['--install','build','--config','Release','--prefix',out])
  smoke(out, join(out,windows ? 'amp-narrator.exe' : 'amp-narrator'))
}
if (import.meta.main) await build(resolve(process.argv[2]),resolve(process.argv[3]),process.argv[4])
