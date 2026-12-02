// SPDX-License-Identifier: AGPL-3.0-only
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { createReadStream, createWriteStream, existsSync } from 'node:fs'
import { chmod, copyFile, mkdir, rename, rm, stat, writeFile } from 'node:fs/promises'
import { basename, join } from 'node:path'
import { Readable } from 'node:stream'
import { pipeline } from 'node:stream/promises'

/**
 * The one download, pinned by size and sha256 per platform (computed from the downloads,
 * 2026-12-03). BtbN's month-end builds are the ones they keep. evermeet.cx publishes no arm64
 * build, so a Mac gets its x86_64 one, which Apple Silicon runs under Rosetta.
 * `strip` drops leading folders, `only` unpacks just what matches, `bin` is the program inside.
 */
export const BUILDS = {
  'win32-x64': {
    url: 'https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-11-30-12-45/ffmpeg-n9.1-7-gb19b76de55-win64-gpl-9.1.zip',
    sha256: '9eed0a1d7afe36f2ecb44c03104a545c62ef87cc017f7d862ea18bffe0204a14',
    size: 204967991,
    unpack: 'zip',
    strip: 1,
    only: '*/bin/ffmpeg.exe',
    bin: ['bin', 'ffmpeg.exe'],
  },
  'darwin-arm64': {
    url: 'https://evermeet.cx/ffmpeg/ffmpeg-9.1.zip',
    sha256: '9962f7b3c01af9ac89673c91df9ef998343a280ac0857c295e2d2a301820598a',
    size: 26555632,
    unpack: 'zip',
    bin: ['ffmpeg'],
  },
}

// Windows ships bsdtar as System32\tar.exe, which reads zip; a `tar` on PATH may be GNU's.
const archiver = () => (process.platform === 'win32' && process.env.SystemRoot ? join(process.env.SystemRoot, 'System32', 'tar.exe') : 'tar')

function extract(archive, to, { strip, only }) {
  return new Promise((resolve, reject) => {
    const args = ['-xf', archive, '-C', to, ...(strip ? ['--strip-components', String(strip)] : []), ...(only ? [only] : [])]
    const tar = spawn(archiver(), args, { stdio: ['ignore', 'ignore', 'pipe'], windowsHide: true })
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

/** The downloader for one folder. `builds` is a parameter so a test can use a local server. */
export function createFetcher(dir, builds = BUILDS, platform = `${process.platform}-${process.arch}`) {
  const into = join(dir, 'ffmpeg')
  const spec = () => {
    const found = builds[platform]
    if (!found) throw new Error(`There is no ffmpeg build pinned for ${platform}.`)
    return found
  }
  const fileName = (one) => basename(new URL(one.url).pathname)
  const marker = join(into, '.ok')

  /** The file, resumed from a `.part` if one is there, whole and checked or an error. */
  async function download(one, onBytes, signal) {
    const part = join(dir, 'ffmpeg.part')
    await mkdir(dir, { recursive: true })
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
      const response = await fetch(one.url, { redirect: 'follow', signal, headers: have > 0 ? { Range: `bytes=${have}-` } : {} })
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
      throw new Error(`ffmpeg came to ${size} bytes, expected ${one.size}`)
    }
    if ((await sha256Of(part)) !== one.sha256) {
      await rm(part, { force: true })
      throw new Error('ffmpeg did not match its checksum, so it was thrown away')
    }
    return part
  }

  const program = () => {
    const one = spec()
    return join(into, ...(one.unpack === 'file' ? [fileName(one)] : one.bin))
  }
  const ready = () => existsSync(marker) && existsSync(program())

  return {
    program,
    ready,
    async fetch(progress, signal) {
      if (ready()) return
      const one = spec()
      const part = await download(one, (bytes) => progress?.(bytes, one.size), signal)
      const tmp = `${into}.tmp`
      await rm(tmp, { recursive: true, force: true })
      await mkdir(tmp, { recursive: true })
      if (one.unpack === 'file') await copyFile(part, join(tmp, fileName(one)))
      else {
        await extract(part, tmp, one)
        await chmod(join(tmp, ...one.bin), 0o755)
      }
      await writeFile(join(tmp, '.ok'), one.sha256)
      await rm(into, { recursive: true, force: true })
      await rename(tmp, into)
      await rm(part, { force: true })
    },
  }
}
