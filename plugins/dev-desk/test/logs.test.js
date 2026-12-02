// SPDX-License-Identifier: AGPL-3.0-only
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterAll, beforeAll, expect, test } from 'vitest'
import { interesting, tail } from '../logs.js'

let dir
beforeAll(() => {
  dir = mkdtempSync(join(tmpdir(), 'dev-desk-logs-'))
})
afterAll(() => rmSync(dir, { recursive: true, force: true }))

const quiet = (n) => Array.from({ length: n }, (_, i) => `step ${i} ok`)
const texts = (out) => out.lines.map((l) => l.text)

test('rust_and_node_errors_found', () => {
  const log = [
    ...quiet(10),
    'error[E0308]: mismatched types',
    '  --> src/main.rs:2:5',
    ...quiet(10),
    'TypeError: x is not a function',
    ...quiet(10),
    'npm ERR! code ELIFECYCLE',
  ].join('\n')
  const out = interesting(log)
  expect(out.kinds).toEqual(['rust', 'error', 'npm'])
  expect(out.lines.find((l) => l.text.startsWith('error[E0308]')).n).toBe(11)
  expect(texts(out)).toContain('  --> src/main.rs:2:5')
  expect(texts(out)).toContain('TypeError: x is not a function')
  expect(texts(out)).toContain('npm ERR! code ELIFECYCLE')
  expect(texts(out)).not.toContain('step 5 ok')
  const twice = interesting(['10:00:01 error: boom', 'at a', ...quiet(10), '10:00:09 error: boom', 'at a'].join('\n'))
  expect(texts(twice).filter((t) => t.endsWith('error: boom'))).toHaveLength(1)
})

test('python_traceback_kept_whole', () => {
  const frames = Array.from({ length: 12 }, (_, i) => `  File "a.py", line ${i}, in f`)
  const out = interesting([...quiet(5), 'Traceback (most recent call last):', ...frames, 'KeyError: 7', ...quiet(5)].join('\n'))
  expect(texts(out)).toEqual(expect.arrayContaining([...frames, 'KeyError: 7']))
  expect(out.kinds).toEqual(['traceback'])
  expect(out.lines).toHaveLength(3 + 1 + 12 + 1 + 3)
})

test('binary_file_refused', async () => {
  const binary = join(dir, 'a.bin')
  writeFileSync(binary, Buffer.from([1, 0, 2]))
  await expect(tail(binary, 10, [dir])).rejects.toThrow('not a text file')
  const text = join(dir, 'a.log')
  writeFileSync(text, 'one\ntwo\nthree\n')
  await expect(tail(text, 2, [dir])).resolves.toBe('two\nthree')
  await expect(tail(text, 2, [])).rejects.toThrow('outside')
})

test('capped_at_120_lines', () => {
  const log = Array.from({ length: 400 }, (_, i) => `error: number ${i}`).join('\n')
  const out = interesting(log)
  expect(out.lines).toHaveLength(120)
  expect(out.lines.at(-1).text).toBe('error: number 399')
})
