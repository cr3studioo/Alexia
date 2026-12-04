// SPDX-License-Identifier: AGPL-3.0-only
import { open } from 'node:fs/promises'
import { Refused } from './git.js'
import { within } from './repos.js'

/** The end of a log file, and the lines of a text that matter. */

export const MOST_TAIL = 2000
const MOST_SHOWN = 120
const MOST_BYTES = 1024 * 1024
const MOST_LINE = 500
const CONTEXT = 3

/** The last `lines` lines of a text file inside the roots (from its last MiB at most). */
export async function tail(path, lines = MOST_TAIL, roots = []) {
  const real = await within(path, roots)
  const handle = await open(real, 'r')
  try {
    const info = await handle.stat()
    if (!info.isFile()) throw new Refused('That is not a file.')
    const length = Math.min(info.size, MOST_BYTES)
    const buffer = Buffer.alloc(length)
    const { bytesRead } = await handle.read(buffer, 0, length, info.size - length)
    const bytes = buffer.subarray(0, bytesRead)
    // shortcut: UTF-16 logs read as binary; decode by byte order mark if one turns up.
    if (bytes.includes(0)) throw new Refused('That is not a text file.')
    const all = bytes.toString('utf8').split(/\r?\n/)
    // A read that began mid-file began mid-line.
    if (info.size > length) all.shift()
    if (all.at(-1) === '') all.pop()
    const most = Math.max(1, Math.min(Math.trunc(Number(lines)) || MOST_TAIL, MOST_TAIL))
    return all.slice(-most).join('\n')
  } finally {
    await handle.close()
  }
}

const KINDS = [
  ['rust', /\berror\[E\d+\]/],
  ['npm', /npm ERR!|npm error\b/],
  ['traceback', /^\s*Traceback \(most recent call last\)/],
  ['panic', /\bpanic(ked)?\b/i],
  ['fatal', /\bfatal\b/i],
  ['exception', /exception\b/i],
  ['error', /error\b/i],
  ['exit', /\b(exit(ed)?( with)?( code| status)|exit=)\s*:?\s*[1-9-]/i],
]

/** Without its time stamp, so the same failure logged twice reads the same. */
const plain = (line = '') => line.replace(/\d{4}-\d\d-\d\d[T ]?|\d\d:\d\d:\d\d([.,]\d+)?Z?/g, '').trim()

/**
 * The lines worth explaining, each with a few lines around it; a Python traceback is kept to
 * its last line. A failure seen before is left out, and past 120 lines the latest win.
 */
export function interesting(text) {
  const all = String(text).split(/\r?\n/)
  const keep = new Set()
  const kinds = new Set()
  const seen = new Set()
  for (let i = 0; i < all.length; i++) {
    const kind = KINDS.find(([, pattern]) => pattern.test(all[i]))?.[0]
    if (!kind) continue
    let end = i
    if (kind === 'traceback') {
      // The frames are indented; the first line that is not is what was raised.
      while (end + 1 < all.length && /^(\s|$)/.test(all[end + 1])) end++
      end = Math.min(end + 1, all.length - 1)
    }
    const block = kind === 'traceback' ? all.slice(i, end + 1) : [all[i], all[i + 1]]
    const key = block.map(plain).join('\n')
    if (!seen.has(key)) {
      seen.add(key)
      kinds.add(kind)
      for (let n = Math.max(0, i - CONTEXT); n <= Math.min(all.length - 1, end + CONTEXT); n++) keep.add(n)
    }
    i = end
  }
  const lines = [...keep]
    .sort((a, b) => a - b)
    .slice(-MOST_SHOWN)
    .map((n) => ({ n: n + 1, text: all[n].slice(0, MOST_LINE) }))
  return { lines, kinds: [...kinds] }
}
