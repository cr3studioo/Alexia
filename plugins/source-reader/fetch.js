// SPDX-License-Identifier: AGPL-3.0-only
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { existsSync } from 'node:fs'
import { chmod, mkdir, rename, writeFile } from 'node:fs/promises'
import { join } from 'node:path'

/** Everything that touches the network or starts a program: the pinned yt-dlp, and bounded GETs. */

export const VERSION = '2026.11.23'
const RELEASE = `https://github.com/yt-dlp/yt-dlp/releases/download/${VERSION}`

const MAC = { file: 'yt-dlp_macos', size: 37478576, sha256: '57654854886d0398a798895aadf5173e2749fbb5e249b9f3728022ab376e11fb' }
/** The release's own digests, read from the GitHub API on 2026-12-02. */
export const BUILDS = {
  'win32-x64': { file: 'yt-dlp.exe', size: 23627865, sha256: '622ed48023cac1daa52a3bf3a6ac38f03514de214b5f0fa069389fd0f6d17e5c' },
  'win32-arm64': { file: 'yt-dlp_arm64.exe', size: 22824772, sha256: '9bb324203d02970b70dab6c9f6a48bd5ff185db7859d562cdacd1dc655ccb72a' },
  'darwin-x64': MAC,
  'darwin-arm64': MAC,
  'linux-x64': { file: 'yt-dlp_linux', size: 41184064, sha256: '249ddb058234276bc449b9cd9492aad9f133bda5923c61a9e39983ae114ef17d' },
  'linux-arm64': { file: 'yt-dlp_linux_aarch64', size: 40807480, sha256: 'fb847a2e4a9ddc8cf5fcfb4bb7f42ba8969ecf72068def0278074f9d300bd13c' },
}

const AGENT = { 'User-Agent': 'Alexia source-reader' }
const patience = (signal, ms) => AbortSignal.any([AbortSignal.timeout(ms), ...(signal ? [signal] : [])])

/** A body no bigger than `most` bytes, or an error. */
async function body(response, most, onBytes) {
  const chunks = []
  let got = 0
  for await (const chunk of response.body) {
    got += chunk.byteLength
    if (got > most) throw new Error('That is bigger than this reads.')
    chunks.push(chunk)
    onBytes?.(got)
  }
  return Buffer.concat(chunks)
}

/** The program, downloaded once into `<dir>/yt-dlp-<version>/` and only kept if its digest matches. */
export async function ensureYtDlp(dir, { signal, onProgress } = {}) {
  const build = BUILDS[`${process.platform}-${process.arch}`]
  if (!build) throw new Error('There is no yt-dlp build for this computer.')
  const folder = join(dir, `yt-dlp-${VERSION}`)
  const program = join(folder, build.file)
  if (existsSync(program)) return program
  const response = await fetch(`${RELEASE}/${build.file}`, { headers: AGENT, signal: patience(signal, 15 * 60_000) })
  if (!response.ok) throw new Error(`GitHub answered ${response.status} for yt-dlp.`)
  const bytes = await body(response, build.size, (got) => onProgress?.(got, build.size))
  if (createHash('sha256').update(bytes).digest('hex') !== build.sha256) {
    throw new Error('The downloaded yt-dlp did not match its checksum, so it was thrown away.')
  }
  await mkdir(folder, { recursive: true })
  // Renamed only once whole and checked, so the file being there means it is the right one.
  await writeFile(`${program}.part`, bytes)
  await chmod(`${program}.part`, 0o755)
  await rename(`${program}.part`, program)
  return program
}

export function run(program, args, { signal } = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(program, args, { stdio: ['ignore', 'ignore', 'pipe'], signal: patience(signal, 20 * 60_000), windowsHide: true })
    let said = ''
    child.stderr.on('data', (chunk) => (said = (said + String(chunk)).slice(-4000)))
    child.on('error', reject)
    child.on('close', (code) => (code === 0 ? resolve() : reject(new Error(said.trim().split('\n').at(-1) || `yt-dlp exited ${code}`))))
  })
}

/** shortcut: refuses private hosts by name and literal address only, not by what a name resolves to. */
export function publicUrl(url) {
  const parsed = new URL(url)
  const host = parsed.hostname.toLowerCase()
  const inside =
    !host.includes('.') ||
    host.startsWith('[') ||
    /\.(localhost|local|internal)\.?$/.test(host) ||
    /^(0|10|127|169\.254|192\.168|172\.(1[6-9]|2\d|3[01]))\./.test(host)
  if (!['https:', 'http:'].includes(parsed.protocol) || inside) throw new Error('That address is not a public web address.')
  return parsed.href
}

async function get(url, { signal, most }) {
  let at = publicUrl(url)
  // Redirects by hand, so every hop is checked before it is asked.
  for (let hop = 0; hop < 8; hop += 1) {
    const response = await fetch(at, { headers: AGENT, redirect: 'manual', signal: patience(signal, 60_000) })
    const next = response.status >= 300 && response.status < 400 && response.headers.get('location')
    if (next) {
      at = publicUrl(new URL(next, at).href)
      continue
    }
    if (response.status === 404) throw new Error('No paper was found for that.')
    if (!response.ok) throw new Error(`${new URL(at).hostname} answered ${response.status}.`)
    return body(response, most)
  }
  throw new Error('That address redirects too many times.')
}

export const getText = async (url, { signal } = {}) => (await get(url, { signal, most: 5e6 })).toString('utf8')

export async function savePdf(url, to, { signal } = {}) {
  const bytes = await get(url, { signal, most: 80 * 1024 * 1024 })
  // A publisher's login page answers 200 too.
  if (bytes.subarray(0, 5).toString('latin1') !== '%PDF-') {
    throw new Error('There is no open-access PDF of that paper that can be read without an account.')
  }
  await writeFile(to, bytes)
  return to
}
