// SPDX-License-Identifier: AGPL-3.0-only
import { mkdtempSync, realpathSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, test, vi } from 'vitest'
import { service } from '../index.js'
import { openQuestions, parse, runs } from '../orca.js'

const dir = realpathSync(mkdtempSync(join(tmpdir(), 'code-workers-')))

function fake(allow) {
  const said = []
  const spawnIt = vi.fn(async (_command, args) => {
    said.push(args[1])
    const result = args[1] === 'run-show' ? { run: { coordinator_handle: 'term_a-1' } } : {}
    return { code: 0, stdout: JSON.stringify({ ok: true, result }), stderr: '' }
  })
  const work = service({
    settings: async () => ({ project_dir: dir }),
    roots: async () => [{ uri: dir }],
    elicit: async () => {
      said.push('asked')
      return { action: 'accept', content: { allow } }
    },
    spawnIt,
    find: (name) => name,
  })
  return { work, spawnIt, said }
}

test('runs_parsed', () => {
  const json = '{"ok":true,"result":{"runs":[{"id":"run_1","objective":"ship","updated_at":"now"}]}}'
  expect(runs(parse(json))).toEqual([{ id: 'run_1', objective: 'ship', updated: 'now' }])
  expect(() => parse('Usage: orca')).toThrow('cannot read')
  expect(() => parse('{"ok":false,"error":{"message":"run_required"}}')).toThrow('run_required')
  const messages = [
    { id: 'msg_1', run_id: 'run_1', type: 'question', thread_id: 'msg_1', body: 'A?' },
    { id: 'msg_2', run_id: 'run_1', type: 'question', thread_id: 'msg_2', body: 'B?' },
    { id: 'msg_3', run_id: 'run_1', type: 'status', thread_id: 'msg_1', body: 'A.' },
  ]
  expect(openQuestions({ messages }, 'run_1')).toEqual([{ id: 'msg_2', question: 'B?' }])
})

test('dispatch_asks_first', async () => {
  const no = fake(false)
  await expect(no.work.dispatch({ run: 'run_1', task: 'task_1' })).rejects.toThrow('did not say yes')
  expect(no.spawnIt).not.toHaveBeenCalled()
  const yes = fake(true)
  await yes.work.dispatch({ run: 'run_1', task: 'task_1' })
  expect(yes.said).toEqual(['asked', 'run-show', 'worker-start'])
  await expect(yes.work.dispatch({ run: 'run_1', task: 'write me a thing' })).rejects.toThrow('task id')
})

test('answer_asks_first', async () => {
  const args = { run: 'run_1', messageId: 'msg_1', answer: 'B' }
  const no = fake(false)
  await expect(no.work.answer(args)).rejects.toThrow('did not say yes')
  expect(no.spawnIt).not.toHaveBeenCalled()
  const yes = fake(true)
  expect(await yes.work.answer(args)).toBe('Answered.')
  expect(yes.said).toEqual(['asked', 'run-show', 'reply'])
})
