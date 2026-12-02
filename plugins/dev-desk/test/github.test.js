// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { comment, createGh, watched } from '../github.js'

const fake = (answer) => {
  const calls = []
  const made = createGh(async (call) => {
    calls.push(call)
    return { code: 0, stdout: '', stderr: '', ...answer(call.args) }
  })
  return { ...made, calls }
}

test('gh_missing_says_install', async () => {
  const { gh, available } = fake(() => ({ missing: true, code: 127 }))
  expect(await available()).toEqual({ installed: false, loggedIn: false })
  await expect(gh(['run', 'list', '--json', 'url'])).rejects.toThrow(/not installed.*Install/)
})

test('not_logged_in_says_gh_auth_login', async () => {
  const { gh, available } = fake(() => ({ code: 1 }))
  expect(await available()).toEqual({ installed: true, loggedIn: false })
  await expect(gh(['run', 'list', '--json', 'url'])).rejects.toThrow('gh auth login')
})

test('comment_body_via_stdin', async () => {
  const { gh, calls } = fake((args) => ({ stdout: args[0] === 'api' ? '{"pull_request":{}}' : 'https://github.com/o/r/pull/3\n' }))
  const body = '--looks like a flag\nsecond line'
  await comment('o/r', 3, body, gh)
  const post = calls.at(-1)
  expect(post.args).toEqual(['pr', 'comment', '3', '-R', 'o/r', '--body-file', '-'])
  expect(post.input).toBe(body)
  expect(post.env.GH_PROMPT_DISABLED).toBe('1')
})

test('never_calls_auth_token', async () => {
  const { gh, calls } = fake(() => ({}))
  for (const args of [
    ['auth', 'token'],
    ['api', 'user', '--method', 'DELETE'],
    ['pr', 'merge', '1'],
    ['pr', 'comment', '1'],
    ['release', 'create', 'v1'],
  ]) {
    await expect(gh(args)).rejects.toThrow('not allowed')
  }
  expect(calls).toEqual([])
})

test('watched_repos_from_setting_or_remotes', async () => {
  const rows = async () => [
    { remote: 'git@github.com:o/a.git' },
    { remote: 'https://github.com/o/b' },
    { remote: 'https://example.invalid/o/c' },
  ]
  expect(await watched('', rows)).toEqual(['o/a', 'o/b'])
  expect(await watched('x/y, -bad', rows)).toEqual(['x/y'])
})
