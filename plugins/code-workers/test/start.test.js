// SPDX-License-Identifier: AGPL-3.0-only
import { mkdtempSync, realpathSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, test, vi } from 'vitest'
import { service, startQuestion } from '../index.js'

const dir = realpathSync(mkdtempSync(join(tmpdir(), 'code-workers-start-')))
const WARNING = 'OpenCode has no sandbox: it can change any file and run any command your account can.'

/** A host whose owner says no, recording every question it is asked. */
function declining() {
  const asked = []
  const spawnIt = vi.fn(async () => ({ code: 128, stdout: '', stderr: '' }))
  const work = service({
    settings: async () => ({ project_dir: dir }),
    roots: async () => [{ uri: dir }],
    elicit: async (request) => (asked.push(request.message), { action: 'decline' }),
    spawnIt,
    find: (name) => name,
  })
  return { work, asked, spawnIt }
}

test('opencode_question_says_no_sandbox', async () => {
  const { work, asked, spawnIt } = declining()
  await expect(work.opencode({ task: 'fix the tests' })).rejects.toThrow('You did not say yes')
  expect(asked).toEqual([`Start OpenCode in ${dir}: fix the tests? ${WARNING}`])
  expect(spawnIt).not.toHaveBeenCalledWith('opencode', expect.anything(), expect.anything())
  expect(startQuestion('opencode', '/home/me/app', 'fix the tests')).toBe(`Start OpenCode in /home/me/app: fix the tests? ${WARNING}`)
})

test('codex_question_unchanged', async () => {
  const { work, asked } = declining()
  await expect(work.codex({ task: 'fix the tests' })).rejects.toThrow('You did not say yes')
  expect(asked).toEqual([`Start Codex in ${dir}: fix the tests?`])
  expect(asked[0]).not.toContain('sandbox')
  const long = 'y'.repeat(1000)
  expect(startQuestion('codex', '/home/me/app', long)).toBe(`Start Codex in /home/me/app: ${'y'.repeat(200)}?`)
})

test('long_task_keeps_warning', async () => {
  const task = `${'refactor everything '.repeat(100)}END`
  const { work, asked } = declining()
  await expect(work.opencode({ task })).rejects.toThrow('You did not say yes')
  expect(asked).toHaveLength(1)
  expect(asked[0].endsWith(WARNING)).toBe(true)
  expect(asked[0].length).toBeLessThan(400)
  expect(asked[0]).not.toContain('END')
  // A long folder leaves less room for the task, never for the warning.
  const deep = `/home/me/${'nested/'.repeat(30)}app`
  const q = startQuestion('opencode', deep, task)
  expect(q.endsWith(WARNING)).toBe(true)
  expect(q.length).toBeLessThan(400)
  expect(q).toContain(deep)
})
