// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { changes, ciItem, EVERY_MS, firstErrors, items, watch } from '../ci.js'
import { previews } from '../triage.js'

const run = (id, conclusion, at, branch = 'main') => ({ id, workflow: 'ci', branch, status: 'completed', conclusion, url: `u${id}`, at })

test('failed_then_fixed_changes', () => {
  const bad = run(1, 'failure', 1)
  const good = run(2, 'success', 2)
  expect(changes([], [bad])).toEqual([{ kind: 'failed', run: bad }])
  expect(changes([bad], [bad])).toEqual([])
  expect(changes([bad], [good, bad])).toEqual([{ kind: 'fixed', run: good }])
  expect(changes([bad], [run(3, 'success', 3, 'other')])).toEqual([])
})

test('first_errors_filtered', async () => {
  const quiet = Array.from({ length: 20 }, (_, i) => `build\tRun\t2026-01-01T00:00:00.0000000Z step ${i} fine`)
  const log = [...quiet, 'build\tRun\t2026-01-01T00:00:01.0000000Z error[E0425]: nothing here', ...quiet].join('\n')
  const lines = await firstErrors('o/r', 7, { gh: async () => log })
  expect(lines).toContain('build: error[E0425]: nothing here')
  expect(lines.length).toBeLessThan(10)
})

test('default_branch_is_high', () => {
  expect(ciItem('o/r', run(1, 'failure', 1), 'main', []).urgency).toBe('high')
  expect(ciItem('o/r', run(1, 'failure', 1, 'topic'), 'main', []).urgency).toBe('normal')
})

const answers = (environment, body) => async (args) => {
  if (args[1].includes('/statuses')) return [{ environment_url: environment }]
  if (args[1].includes('/deployments')) return [{ id: 5 }]
  return [
    { user: { type: 'Bot' }, body },
    { user: { type: 'User' }, body: 'https://person.netlify.app' },
  ]
}
const pull = { repo: 'o/r', number: 1, headRefOid: 'abcdef1' }

test('preview_urls_from_deployment_and_bot_comment', async () => {
  const gh = answers(
    'https://env.example.invalid/',
    'Ready: [open](https://app-git-x.vercel.app/) and https://vercel.app.example.invalid/',
  )
  expect(await previews(pull, { gh })).toEqual(['https://env.example.invalid/', 'https://app-git-x.vercel.app/'])
})

test('http_preview_ignored', async () => {
  const gh = answers('http://env.example.invalid/', 'http://x.pages.dev')
  expect(await previews(pull, { gh })).toEqual([])
})

test('notice_rate_limited_to_5_minutes', async () => {
  let calls = 0
  let conclusion = 'failure'
  let id = 1
  const gh = async (args) => {
    calls++
    const command = `${args[0]} ${args[1]}`
    if (command === 'api user') return { login: 'me' }
    if (command === 'run list') {
      const updatedAt = new Date(id * 1000).toISOString()
      return [{ databaseId: id, workflowName: 'ci', headBranch: 'main', status: 'completed', conclusion, url: 'u', updatedAt }]
    }
    if (command === 'repo view') return { defaultBranchRef: { name: 'main' } }
    if (command === 'run view') return 'build\tRun\terror: broke'
    return []
  }
  const options = { repos: ['o/r'], gh }
  const first = await watch(undefined, { ...options, now: 1_000_000 })
  expect(items(first).map((i) => i.key)).toEqual(['dev-desk:ci:o/r:1'])
  expect(items(first)[0].text).toContain('error: broke')

  const before = calls
  expect(await watch(first, { ...options, now: 1_000_000 + EVERY_MS - 1 })).toBe(first)
  expect(calls).toBe(before)

  conclusion = 'success'
  id = 2
  const later = await watch(first, { ...options, now: 1_000_000 + EVERY_MS })
  expect(calls).toBeGreaterThan(before)
  expect(items(later)).toEqual([])
})
