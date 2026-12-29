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
    const r = await fetch(source, { signal: AbortSignal.timeout(360000) })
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
  assert.equal(hash(model), '55b2f730a6e01dc0b60318d2a54b6a93d651866a7fd78ac66b04ae19bd785e30')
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

// Lab owns the offline recognizer shared by Genius and Bookshelf.
async function speech(tmp, stage, windows, notices) {
  const dir = join(stage, 'assets')
  mkdirSync(join(dir, 'models'), { recursive: true })
  const src = join(tmp, 'whisper.cpp-1.9.6')
  writeFileSync(join(tmp, 'whisper.tar.gz'), await load({
    url: 'https://codeload.github.com/ggml-org/whisper.cpp/tar.gz/refs/tags/v1.9.6',
    sha256: '7ab15dc88022d2425ad94dcffd8abbf1b6d7018089b4e48d6b40780738e0b445'
  }))
  const cmake = args => execFileSync('cmake', args, {cwd:tmp,stdio:'inherit'})
  cmake(['-E', 'tar', 'xf', 'whisper.tar.gz'])
  cmake(['-S', src, '-B', 'speech', '-DCMAKE_BUILD_TYPE=Release', '-DBUILD_SHARED_LIBS=OFF',
    '-DGGML_NATIVE=OFF', '-DGGML_OPENMP=OFF', '-DWHISPER_BUILD_TESTS=OFF', '-DWHISPER_BUILD_EXAMPLES=ON'])
  cmake(['--build','speech','--config','Release','--target','whisper-cli','--parallel','2'])
  const exe = windows ? 'whisper-cli.exe' : 'whisper-cli'
  copyFileSync(join(tmp,'speech','bin',windows ? 'Release' : '',exe),join(dir,exe))
  copyFileSync(join(src,'LICENSE'),join(notices,'whisper.cpp.txt'))
  writeFileSync(join(notices,'whisper-model.txt'), await load({
    url:'https://raw.githubusercontent.com/openai/whisper/main/LICENSE',
    sha256:'b5d65a59060e68c4ff940e1eddfa6f94b2d68fdf58ed7f4dd57721c997e35e9d'
  }))
  const model = join(dir,'models','ggml-base.en.bin')
  writeFileSync(model, await load({
    url:'https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base.en-q5_1.bin',
    sha256:'4baf70dd0d7c4247ba2b81fafd9c01005ac77c2f9ef064e00dcf195d0e2fdd2f'
  }))
  const heard = execFileSync(join(dir,exe), ['-m',model,'-f',join(src,'samples','jfk.wav'),'-nt','-np'],
    {encoding:'utf8',timeout:90000})
  assert.match(heard,/country/i, 'Lab speech recognition failed')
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
    else if (name === 'af_heart.bin' || name === 'scnet.int8.onnx') writeFileSync(join(out,name), data)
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
  await speech(tmp, stage, windows, notices)
  // Exercise independent Linux sessions. Every launch must pass, including the first.
  const launches = windows ? 1 : 3
  for (let n = 1; n <= launches; n++) {
    smoke(out, join(out, windows ? 'amp-narrator.exe' : 'amp-narrator'))
    console.log('Narrator smoke passed', n, 'of', launches)
  }
}
if (import.meta.main) await build(resolve(process.argv[2]),resolve(process.argv[3]),process.argv[4])
