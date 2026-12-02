// SPDX-License-Identifier: AGPL-3.0-only
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { createReadStream, createWriteStream, readFileSync } from 'node:fs'
import { copyFile, mkdir, rename, rm, stat, writeFile } from 'node:fs/promises'
import { basename, join } from 'node:path'
import { Readable } from 'node:stream'
import { pipeline } from 'node:stream/promises'

const CLI = 'https://github.com/AsamK/signal-cli/releases/download/v0.14.10'
const JRE = 'https://github.com/adoptium/temurin25-binaries/releases/download/jdk-25.0.5.1%2B2'

/**
 * Everything this plugin downloads, pinned by size and sha256 (checked 2026-12-02: GitHub's asset
 * digest for signal-cli, api.adoptium.net's checksum for the JREs). signal-cli 0.14 needs Java 25.
 * Signal turns old clients away, so these want bumping every few months.
 */
export const DOWNLOADS = {
  'signal-cli': { url: `${CLI}/signal-cli-0.14.10.tar.gz`, sha256: '706a57d9faae7525cf732936efdabf210146e3c83f9e8ae7e4e62f5946121c33', size: 126454438, unpack: 'tar', strip: 1 },
  'jre-win32-x64': { url: `${JRE}/OpenJDK25U-jre_x64_windows_hotspot_25.0.5.1_2.zip`, sha256: '3260a1b9899f30ac80d737daafc053042c525249f52d066101fbf81d78d73f25', size: 58599439, unpack: 'tar', strip: 1 },
  'jre-darwin-arm64': { url: `${JRE}/OpenJDK25U-jre_aarch64_mac_hotspot_25.0.5.1_2.tar.gz`, sha256: '70adbb3ce5cf924c8b60dd84272fdd5fba6d021014aa0c1f5cf66a198bd270c5', size: 56303568, unpack: 'tar', strip: 1 },
}

/** What this computer needs, or an error for one that has no pinned Java. */
export function needed(platform = process.platform, arch = process.arch) {
  const jre = `jre-${platform}-${arch}`
  if (!DOWNLOADS[jre]) throw new Error('Signal works on 64-bit Windows and Apple silicon Macs only.')
  return ['signal-cli', jre]
}

// Windows ships bsdtar as System32\tar.exe, which reads zip and gz; a `tar` on PATH may be GNU's.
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
 * The downloader for one folder. `table` is a parameter so a test can point it at a local
 * server. `fetch(names, progress)` calls `progress(done, total, name)` over the bytes of every
 * name still missing.
 */
export function createFetcher(dir, table = DOWNLOADS) {
  const spec = (name) => {
    const found = table[name]
    if (!found) throw new Error(`${name} is not a download this plugin knows`)
    return found
  }
  const fileName = (one) => basename(new URL(one.url).pathname)
  /** The marker holds the checksum, so a new pin is fetched over an old install. */
  const done = (name) => {
    const { sha256 } = spec(name)
    try {
      return readFileSync(join(dir, name, '.ok'), 'utf8') === sha256
    } catch {
      return false
    }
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
