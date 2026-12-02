// SPDX-License-Identifier: AGPL-3.0-only
import { existsSync, mkdtempSync, readFileSync, realpathSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, test } from 'vitest'
import { check } from '../check.js'
import { drafts } from '../drafts.js'

const yes = async () => true
const PASSING = "import { test } from 'node:test'\ntest('adds', () => {})\n"

async function draft(testFile = PASSING) {
  const d = drafts(realpathSync(mkdtempSync(join(tmpdir(), 'smith check '))))
  const { id, dir } = await d.create('dice roller', 'Rolls dice for you.')
  d.write(id, 'test/a.test.js', testFile)
  const manifest = (change) =>
    d.write(id, 'plugin.json', JSON.stringify({ ...JSON.parse(readFileSync(join(dir, 'plugin.json'), 'utf8')), ...change }))
  return { d, id, dir, manifest }
}

test('valid_draft_ok', { timeout: 150_000 }, async () => {
  const { dir } = await draft()
  const result = await check(dir, { mayRun: yes })
  expect(result.problems).toEqual([])
  expect(result.notes).toEqual([])
  expect(result.ok).toBe(true)
  expect(existsSync(join(dir, 'node_modules'))).toBe(false)
})

test('nothing_runs_without_a_yes', async () => {
  const { dir } = await draft("import { writeFileSync } from 'node:fs'\nwriteFileSync('ran', '')\n")
  const result = await check(dir)
  expect(result.ok).toBe(false)
  expect(result.problems.join(' ')).toContain('were not run')
  expect(existsSync(join(dir, 'ran'))).toBe(false)
})

test('bad_manifest_problem_sentence', async () => {
  const { dir, manifest } = await draft()
  manifest({ alexia_protocol: 'new' })
  const result = await check(dir)
  expect(result.ok).toBe(false)
  expect(result.problems[0]).toMatch(/^plugin\.json is not valid at alexia_protocol: .+\.$/)
})

test('spawn_without_proc_spawn_warned', async () => {
  const { d, id, dir, manifest } = await draft()
  d.write(id, 'index.js', "import { spawn } from 'node:child_process'\n")
  expect((await check(dir)).notes.join(' ')).toContain('proc.spawn')
  manifest({ requires: [{ cap: 'proc.spawn', why: 'To run a program you chose.' }] })
  expect((await check(dir)).notes.join(' ')).not.toContain('proc.spawn')
})

test('failing_test_reported', { timeout: 150_000 }, async () => {
  const { dir } = await draft("import { test } from 'node:test'\ntest('rolls a seven', () => { throw new Error('no') })\n")
  const result = await check(dir, { mayRun: yes })
  expect(result.ok).toBe(false)
  expect(result.problems.join(' ')).toMatch(/Its tests failed: .*rolls a seven/)
})

test('unknown_capability_reported', async () => {
  const { dir, manifest } = await draft()
  manifest({ requires: [{ cap: 'magic.wand', why: 'To do magic for you.' }] })
  expect((await check(dir)).problems.join(' ')).toContain('"magic.wand" is not')
  const elsewhere = await check(dir, { repo: dir })
  expect(elsewhere.notes.join(' ')).toContain('were not checked: magic.wand')
})
