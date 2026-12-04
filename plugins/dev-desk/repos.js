// SPDX-License-Identifier: AGPL-3.0-only
import { lstat, readdir, realpath, stat } from 'node:fs/promises'
import { basename, isAbsolute, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { git, Refused } from './git.js'

/** Finding repositories inside the opened folders, and saying how each one stands. */

const SKIP = new Set(['node_modules', 'target', '.venv', 'dist'])
const MOST_REPOS = 500

/** Root URIs or plain paths, as real absolute paths. */
export async function realRoots(roots) {
  const out = []
  for (const root of roots ?? []) {
    const raw = typeof root === 'string' ? root : root?.uri
    if (!raw) continue
    let path
    try {
      path = raw.startsWith('file:') ? fileURLToPath(raw) : raw
    } catch {
      continue
    }
    if (isAbsolute(path)) out.push(await realpath(path).catch(() => resolve(path)))
  }
  return out
}

/** The real path of `path`, refused unless it is inside one of the roots (links resolved). */
export async function within(path, roots) {
  if (typeof path !== 'string' || !isAbsolute(path)) throw new Refused('Give the full path.')
  const real = await realpath(path).catch(() => {
    throw new Refused('There is nothing at that path.')
  })
  const fold = (p) => (process.platform === 'win32' ? p.toLowerCase() : p)
  const inside = (await realRoots(roots)).some((root) => {
    const rel = relative(fold(root), fold(real))
    return rel !== '..' && !rel.startsWith(`..${sep}`) && !isAbsolute(rel)
  })
  if (!inside) throw new Refused('That is outside the folders you opened.')
  return real
}

/** Every repository at most `depth` folders below a root. Links are not followed. */
export async function scan(roots, depth = 3) {
  const found = new Set()
  const walk = async (dir, level) => {
    if (found.size >= MOST_REPOS) return
    const entries = await readdir(dir, { withFileTypes: true }).catch(() => [])
    if (entries.some((e) => e.name === '.git')) {
      found.add(dir)
      return
    }
    if (level >= depth) return
    for (const e of entries) {
      if (e.isDirectory() && !SKIP.has(e.name)) await walk(join(dir, e.name), level + 1)
    }
  }
  for (const root of await realRoots(roots)) await walk(root, 0)
  return [...found]
}

/** A folder that is itself a repository. Without this git would walk up into a parent. */
export async function isRepo(path) {
  return lstat(join(path, '.git')).then(
    () => true,
    () => false,
  )
}

/** `status --porcelain=v2 --branch -z`: the branch lines and the changed paths. */
function parseStatus(text) {
  const out = { branch: '', ahead: 0, behind: 0, files: [] }
  const records = text.split('\0')
  for (let i = 0; i < records.length; i++) {
    const record = records[i]
    if (record.startsWith('# branch.head ')) out.branch = record.slice(14)
    else if (record.startsWith('# branch.ab ')) {
      const [ahead, behind] = record.slice(12).split(' ')
      out.ahead = Math.abs(Number(ahead))
      out.behind = Math.abs(Number(behind))
    } else if (/^[12u?] /.test(record)) {
      // The path is what follows a fixed number of space-separated fields, and may hold spaces.
      const skip = { 1: 8, 2: 9, u: 10, '?': 1 }[record[0]]
      out.files.push(record.split(' ').slice(skip).join(' '))
      // A rename is followed by a record of its own holding the old path.
      if (record[0] === '2') i++
    }
  }
  return out
}

/** The newest `count` commits of HEAD. An empty repository has none. */
async function lastCommits(path, count) {
  const { code, stdout } = await git(['log', `-${count}`, '--format=%h%x1f%s%x1f%an%x1f%at%x1e', '--'], path)
  if (code !== 0) return []
  return stdout
    .split('\x1e')
    .map((r) => r.trim())
    .filter(Boolean)
    .map((r) => {
      const [hash, subject, author, at] = r.split('\x1f')
      return { hash, subject, at: Number(at) * 1000, author }
    })
}

/** `dirty.oldestMs` is the oldest modification time among the uncommitted files, or null. */
export async function summary(path) {
  const { code, stdout } = await git(['status', '--porcelain=v2', '--branch', '-z', '--untracked-files=all'], path)
  if (code !== 0) throw new Refused('Git could not read that repository.')
  const status = parseStatus(stdout)
  let oldestMs = null
  // shortcut: one stat per changed file, first 2000 only; enough unless a build folder is not ignored.
  for (const file of status.files.slice(0, 2000)) {
    // A deleted file has no time to read.
    const at = await stat(join(path, file)).then(
      (s) => s.mtimeMs,
      () => null,
    )
    if (at !== null && (oldestMs === null || at < oldestMs)) oldestMs = at
  }
  return {
    name: basename(path),
    branch: status.branch,
    ahead: status.ahead,
    behind: status.behind,
    dirty: { files: status.files.length, oldestMs },
    lastCommits: await lastCommits(path, 5),
  }
}

/** The first remote's address, without any user name or token written into it. */
export async function remoteOf(path) {
  const { stdout } = await git(['remote', '-v'], path)
  const url = stdout.split('\n')[0]?.split(/\s+/)[1] ?? ''
  return url.replace(/^([a-z+]+:\/\/)[^/]*@/i, '$1')
}

/** What differs from the last commit, as `git diff --stat` says it. */
export async function changes(path) {
  const { code, stdout } = await git(['diff', '--stat', 'HEAD', '--'], path)
  return code === 0 ? stdout.trimEnd() : ''
}
