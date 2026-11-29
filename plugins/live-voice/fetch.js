// SPDX-License-Identifier: AGPL-3.0-only
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { createReadStream, createWriteStream, existsSync } from 'node:fs'
import { copyFile, mkdir, rename, rm, stat, writeFile } from 'node:fs/promises'
import { basename, join } from 'node:path'
import { Readable } from 'node:stream'
import { pipeline } from 'node:stream/promises'

const WHISPER = 'https://github.com/ggml-org/whisper.cpp/releases/download/v1.8.2'
const HF = 'https://huggingface.co/ggerganov/whisper.cpp/resolve/main'
const SHERPA = 'https://github.com/k2-fsa/sherpa-onnx/releases/download'

/**
 * Everything this plugin downloads, pinned by size and sha256 (checked 2026-11-29: the GitHub
 * digests are the release's own, the Hugging Face ones the LFS object ids, and the
 * keyword-spotting archive's was computed from the download).
 * `unpack`: `zip`/`tar` extract into `<own dir>/<name>`; `file` keeps one file there.
 * `strip` drops that many leading folders from an archive.
 */
export const MODELS = {
  'whisper-cuda': { url: `${WHISPER}/whisper-cublas-12.4.0-bin-x64.zip`, sha256: '54a3c012e6c567e2e8bed874cdf49c55f018ec8d90bb5d5271568aa573291b2d', size: 457274520, unpack: 'zip' },
  'whisper-cpu': { url: `${WHISPER}/whisper-bin-x64.zip`, sha256: 'b1514ebc099765e39fa37eb780b92a140a94c86bb0b3b3d98226b38825979732', size: 3832432, unpack: 'zip' },
  'stt-large-v3-turbo': { url: `${HF}/ggml-large-v3-turbo-q5_0.bin`, sha256: '394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2', size: 574041195, unpack: 'file' },
  'stt-small': { url: `${HF}/ggml-small.bin`, sha256: '1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b', size: 487601967, unpack: 'file' },
  'stt-base': { url: `${HF}/ggml-base.bin`, sha256: '60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe', size: 147951465, unpack: 'file' },
  'silero-vad': { url: `${SHERPA}/asr-models/silero_vad.onnx`, sha256: '9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6', size: 643854, unpack: 'file' },
  'kws-gigaspeech': { url: `${SHERPA}/kws-models/sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01.tar.bz2`, sha256: 'f170013b4716e41b62b9bfd809687c207cef798ef9bc6534d524e17af9b6561a', size: 17626723, unpack: 'tar', strip: 1 },
  'speaker-embedding': { url: `${SHERPA}/speaker-recongition-models/wespeaker_en_voxceleb_resnet34.onnx`, sha256: '5ef208a9da1453335308a6b6f4e6dfbd7e183a38b604de0a57664f45d257fe94', size: 26534365, unpack: 'file' },
  'kokoro-multi-lang': { url: `${SHERPA}/tts-models/kokoro-multi-lang-v1_0.tar.bz2`, sha256: '60703707bc05ccd48d60e1eb723f38b07d6e474795a0b6a588d7220400e0f7a4', size: 349886476, unpack: 'tar', strip: 1 },
  'piper-cs-jirka': { url: `${SHERPA}/tts-models/vits-piper-cs_CZ-jirka-medium.tar.bz2`, sha256: '321aafd83dd89b3d5b2c36c5898e0710d4f472f3c191cb7f73901a89b7f8539f', size: 67212775, unpack: 'tar', strip: 1 },
}

// Windows ships bsdtar as System32\tar.exe, which reads zip and bz2; a `tar` on PATH may be GNU's.
const archiver = () => (process.platform === 'win32' && process.env.SystemRoot ? join(process.env.SystemRoot, 'System32', 'tar.exe') : 'tar')

function extract(archive, to, strip) {
  return new Promise((resolve, reject) => {
    const args = ['-xf', archive, '-C', to, ...(strip ? ['--strip-components', String(strip)] : [])]
    const tar = spawn(archiver(), args, { stdio: ['ignore', 'ignore', 'pipe'] })
    let said = ''
    tar.stderr.on('data', (chunk) => (said += String(chunk)))
    tar.on('error', reject)
    tar.on('close', (code) =>
      code === 0 ? resolve() : reject(new Error(`could not unpack ${basename(archive)}: ${said.trim() || `tar exited ${code}`}`)),
    )
  })
}

async function sha256Of(file) {
  const hash = createHash('sha256')
  await pipeline(createReadStream(file), hash)
  return hash.digest('hex')
}

/**
 * The downloader for one folder. `models` is a parameter so a test can point it at a local
 * server. `fetch(names, progress)` calls `progress(done, total, name)` over the bytes of every
 * name still missing.
 */
export function createFetcher(dir, models = MODELS) {
  const spec = (name) => {
    const found = models[name]
    if (!found) throw new Error(`${name} is not a model this plugin knows`)
    return found
  }
  const fileName = (one) => basename(new URL(one.url).pathname)
  const done = (name) => {
    spec(name)
    return existsSync(join(dir, name, '.ok'))
  }

  /** The file, resumed from a `.part` if one is there, whole and checked or an error. */
  async function download(name, one, onBytes) {
    const part = join(dir, '_downloads', `${name}.part`)
    await mkdir(join(dir, '_downloads'), { recursive: true })
    let have = 0
    try {
      have = (await stat(part)).size
    } catch {
      // none yet
    }
    if (have > one.size) {
      await rm(part, { force: true })
      have = 0
    }
    if (have < one.size) {
      const response = await fetch(one.url, { redirect: 'follow', headers: have > 0 ? { Range: `bytes=${have}-` } : {} })
      if (!response.ok || !response.body) throw new Error(`${one.url} answered ${response.status} ${response.statusText}`)
      // 200 to a Range request means the server sent everything: start over.
      if (have > 0 && response.status !== 206) have = 0
      let got = have
      onBytes(got)
      await pipeline(
        async function* () {
          for await (const chunk of Readable.fromWeb(response.body)) {
            got += chunk.byteLength
            onBytes(got)
            yield chunk
          }
        },
        createWriteStream(part, { flags: have > 0 ? 'a' : 'w' }),
      )
    }
    const size = (await stat(part)).size
    if (size !== one.size) {
      await rm(part, { force: true })
      throw new Error(`${name} came to ${size} bytes, expected ${one.size}`)
    }
    if ((await sha256Of(part)) !== one.sha256) {
      await rm(part, { force: true })
      throw new Error(`${name} did not match its checksum, so it was thrown away`)
    }
    return part
  }

  async function install(name, onBytes) {
    const one = spec(name)
    const part = await download(name, one, onBytes)
    const into = join(dir, `${name}.tmp`)
    await rm(into, { recursive: true, force: true })
    await mkdir(into, { recursive: true })
    if (one.unpack === 'file') await copyFile(part, join(into, fileName(one)))
    else await extract(part, into, one.strip)
    await writeFile(join(into, '.ok'), one.sha256)
    await rm(join(dir, name), { recursive: true, force: true })
    await rename(into, join(dir, name))
    await rm(part, { force: true })
  }

  return {
    /** A folder for an archive, the file itself for a single file. */
    path(name) {
      const one = spec(name)
      return one.unpack === 'file' ? join(dir, name, fileName(one)) : join(dir, name)
    },
    ready: (names) => names.every(done),
    async fetch(names, progress) {
      const todo = names.filter((name) => !done(name))
      const total = todo.reduce((sum, name) => sum + spec(name).size, 0)
      let finished = 0
      for (const name of todo) {
        await install(name, (bytes) => progress?.(finished + bytes, total, name))
        finished += spec(name).size
      }
      if (todo.length > 0) progress?.(total, total, 'done')
    },
  }
}
