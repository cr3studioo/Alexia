// SPDX-License-Identifier: AGPL-3.0-only
import { execFileSync } from 'node:child_process'
import { existsSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterAll, beforeAll, expect, test } from 'vitest'
import { git, Refused } from '../git.js'

let dir
const run = (...args) => execFileSync('git', ['-c', 'user.name=T', '-c', 'user.email=t@example.invalid', '-c', 'commit.gpgsign=false', ...args], { cwd: dir })

beforeAll(() => {
  dir = mkdtempSync(join(tmpdir(), 'dev-desk-git-'))
  run('init', '-q')
  run('commit', '-q', '--allow-empty', '-m', 'first')
}, 60_000)
afterAll(() => rmSync(dir, { recursive: true, force: true }))

test('write_subcommand_refused', async () => {
  for (const args of [
    ['commit', '--allow-empty', '-m', 'x'],
    ['push'],
    ['tag', 'v9'],
    ['remote', 'add', 'o', 'u'],
    ['diff'],
    ['log', '--output=out.txt'],
    ['constructor'],
  ]) {
    await expect(git(args, dir)).rejects.toThrow(Refused)
  }
  expect((await git(['tag', '--list'], dir)).stdout).toBe('')
  expect(existsSync(join(dir, 'out.txt'))).toBe(false)
}, 60_000)

test('no_shell_used', async () => {
  const format = 'a && echo $(whoami) | b > made.txt'
  const out = await git(['log', '-1', `--format=tformat:${format}`], dir)
  expect(out).toEqual({ code: 0, stdout: `${format}\n` })
  expect(existsSync(join(dir, 'made.txt'))).toBe(false)
}, 60_000)
