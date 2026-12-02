// SPDX-License-Identifier: AGPL-3.0-only
import { mkdtempSync, realpathSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, test, vi } from 'vitest'
import { argsFor, parseEvents } from '../codex.js'
import { service } from '../index.js'

const dir = realpathSync(mkdtempSync(join(tmpdir(), 'code-workers-')))
// the shape of codex-cli 0.160.0's `exec --json`
const LINES = [
  '{"type":"thread.started","thread_id":"t"}',
  '{"type":"turn.started"}',
  '{"type":"item.completed","item":{"id":"i0","type":"command_execution","command":"ls","aggregated_output":"","exit_code":0,"status":"completed"}}',
  '{"type":"item.completed","item":{"id":"i1","type":"agent_message","text":"Done."}}',
  '{"type":"turn.completed","usage":{}}',
]

function fake(allow) {
  const spawnIt = vi.fn(async (command, args, options) => {
    if (command === 'git') return { code: 128, stdout: '', stderr: '' }
    LINES.forEach((line) => options.onLine(line))
    return { code: 0, stdout: '', stderr: '' }
  })
  const work = service({
    settings: async () => ({ project_dir: dir }),
    roots: async () => [{ uri: dir }],
    elicit: async () => (allow ? { action: 'accept', content: { allow: true } } : { action: 'decline' }),
    spawnIt,
    find: (name) => name,
  })
  return { work, spawnIt }
}

test('task_goes_on_stdin_not_argv', async () => {
  const { work, spawnIt } = fake(true)
  const task = 'rename the "thing" & test it'
  await work.codex({ task })
  const [, args, options] = spawnIt.mock.calls.find(([command]) => command === 'codex')
  expect(options.input).toBe(task)
  expect(args.join(' ')).not.toContain('rename')
  expect(args.at(-1)).toBe('-')
})

test('sandbox_workspace_write_always', () => {
  expect(argsFor(dir).join(' ')).toContain('--sandbox workspace-write')
  expect(argsFor(dir)).toContain(dir)
})

test('final_message_parsed', async () => {
  expect(parseEvents(['not json', ...LINES])).toEqual({ final: 'Done.', progress: ['Ran ls'], error: '' })
  expect(parseEvents(['{"type":"turn.failed","error":{"message":"no sign-in"}}']).error).toBe('no sign-in')
  expect(await fake(true).work.codex({ task: 'x' })).toBe('Done.')
})

test('declined_never_spawns', async () => {
  const { work, spawnIt } = fake(false)
  await expect(work.codex({ task: 'x' })).rejects.toThrow('did not say yes')
  expect(spawnIt).not.toHaveBeenCalled()
})
