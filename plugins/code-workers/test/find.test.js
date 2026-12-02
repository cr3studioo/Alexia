// SPDX-License-Identifier: AGPL-3.0-only
import { chmodSync, mkdirSync, mkdtempSync, realpathSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, test } from 'vitest'
import { exec, program, scopedDir } from '../find.js'
import { service } from '../index.js'

const base = realpathSync(mkdtempSync(join(tmpdir(), 'code workers & ')))

test('missing_program_status_says_not_found', async () => {
  const name = process.platform === 'win32' ? 'codex.cmd' : 'codex'
  writeFileSync(join(base, name), '')
  chmodSync(join(base, name), 0o755)
  expect(program('codex', '', { PATH: base })).toBe(join(base, name))
  expect(program('opencode', '', { PATH: base })).toBe(null)
  expect(program('codex', join(base, 'nothing'), { PATH: base })).toBe(null)
  const work = service({ settings: async () => ({}), find: (n) => (n === 'codex' ? n : null) })
  expect(await work.found()).toBe('Codex: found · OpenCode: not found · Orca: not found')
})

test('dir_outside_roots_refused', async () => {
  const root = join(base, 'root')
  const other = join(base, 'root-other')
  mkdirSync(join(root, 'in'), { recursive: true })
  mkdirSync(other)
  expect(await scopedDir('', root, [{ uri: root }])).toBe(root)
  expect(await scopedDir(join(root, 'in'), '', [{ uri: root }])).toBe(join(root, 'in'))
  await expect(scopedDir(other, root, [{ uri: root }])).rejects.toThrow('outside')
  await expect(scopedDir(join(root, '..'), root, [{ uri: root }])).rejects.toThrow('outside')
  await expect(scopedDir(root, '', [])).rejects.toThrow('outside')
})

test('exec_gives_stdin_and_escapes_a_shim', async () => {
  const echo = join(base, 'echo.js')
  writeFileSync(echo, "let s='';process.stdin.on('data',d=>s+=d).on('end',()=>console.log(JSON.stringify([process.argv.slice(2),s])))")
  const said = 'a & b "c" %PATH%'
  let command = process.execPath
  let args = [echo, said]
  if (process.platform === 'win32') {
    command = join(base, 'echo.cmd')
    writeFileSync(command, `@"${process.execPath}" "%~dp0echo.js" %*\r\n`)
    args = [said]
  }
  const out = await exec(command, args, { input: 'task\n"two"', timeoutMs: 60_000 })
  expect(JSON.parse(out.stdout)).toEqual([[said], 'task\n"two"'])
}, 90_000)
