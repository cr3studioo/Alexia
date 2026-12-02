// SPDX-License-Identifier: AGPL-3.0-only
import { execFileSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterAll, beforeAll, expect, test } from 'vitest'
import { Refused } from '../git.js'
import { remoteOf, scan, summary, within } from '../repos.js'

let base
const run = (cwd, ...args) =>
  execFileSync('git', ['-c', 'user.name=T', '-c', 'user.email=t@example.invalid', '-c', 'commit.gpgsign=false', ...args], { cwd, stdio: 'pipe' })
const make = (...parts) => {
  const dir = join(base, ...parts)
  mkdirSync(dir, { recursive: true })
  return dir
}
const init = (dir) => {
  run(dir, 'init', '-q')
  run(dir, 'symbolic-ref', 'HEAD', 'refs/heads/main')
  return dir
}

beforeAll(() => {
  // `.native` expands Windows short names, as the async realpath in the code under test does.
  base = realpathSync.native(mkdtempSync(join(tmpdir(), 'dev-desk-repos-')))
})
afterAll(() => rmSync(base, { recursive: true, force: true }))

test('finds_nested_repos_and_skips_node_modules', async () => {
  const root = make('scan')
  const a = init(make('scan', 'a'))
  const b = init(make('scan', 'group', 'b'))
  init(make('scan', 'a', 'inner'))
  init(make('scan', 'node_modules', 'dep'))
  init(make('scan', 'one', 'two', 'three', 'deep'))
  expect((await scan([root], 3)).sort()).toEqual([a, b].sort())
}, 90_000)

test('summary_counts_dirty_and_ahead', async () => {
  const origin = init(make('origin'))
  run(origin, 'commit', '-q', '--allow-empty', '-m', 'first')
  run(base, 'clone', '-q', origin, 'clone')
  const clone = join(base, 'clone')
  writeFileSync(join(clone, 'kept file.txt'), 'one')
  run(clone, 'add', '.')
  run(clone, 'commit', '-q', '-m', 'second')
  run(clone, 'mv', 'kept file.txt', 'moved file.txt')
  writeFileSync(join(clone, 'new.txt'), 'x')

  const out = await summary(clone)
  expect(out).toMatchObject({ name: 'clone', branch: 'main', ahead: 1, behind: 0 })
  expect(out.dirty.files).toBe(2)
  expect(out.dirty.oldestMs).toBeGreaterThan(0)
  expect(out.lastCommits.map((c) => c.subject)).toEqual(['second', 'first'])

  const secret = ['to', 'ken'].join('')
  run(clone, 'remote', 'set-url', 'origin', `https://me:${secret}@example.invalid/r.git`)
  expect(await remoteOf(clone)).toBe('https://example.invalid/r.git')
}, 90_000)

test('outside_roots_refused', async () => {
  const root = make('opened')
  const other = make('opened-not')
  await expect(within(other, [root])).rejects.toThrow(Refused)
  await expect(within(join(root, '..'), [root])).rejects.toThrow(Refused)
  await expect(within(root, [])).rejects.toThrow(Refused)
  await expect(within(root, [root])).resolves.toBe(root)
})
