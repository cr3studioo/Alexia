// SPDX-License-Identifier: AGPL-3.0-only
import { execFileSync } from 'node:child_process'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, test } from 'vitest'
import { Refused } from '../git.js'
import { commits, draft, group } from '../notes.js'

const of = (...subjects) => subjects.map((subject, i) => ({ hash: `h${i}`, subject, body: '' }))

test('conventional_commits_grouped', () => {
  const groups = group(of('feat(ui): dark mode', 'fix: crash', 'Add export', 'Remove old flag', 'tidy'))
  expect(groups.map((g) => [g.title, g.items.map((i) => i.text)])).toEqual([
    ['Features', ['ui: dark mode', 'Add export']],
    ['Fixes', ['crash']],
    ['Removed', ['Remove old flag']],
    ['Other', ['tidy']],
  ])
})

test('breaking_first', () => {
  const list = [...of('feat: a', 'feat!: new config'), { hash: 'z', subject: 'fix: b', body: 'BREAKING CHANGE: gone' }]
  const text = draft(group(list), { version: '2.0.0', date: '2026-01-02' })
  expect(text.startsWith('# 2.0.0 (2026-01-02)\n\n## Breaking changes\n\n- new config (h1)\n- b (z)')).toBe(true)
  expect(text.indexOf('## Features')).toBeGreaterThan(text.indexOf('## Breaking changes'))
})

test('range_from_latest_tag', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'dev-desk-notes-'))
  // Each commit gets its own second, so "newest tag" has one answer.
  let clock = 1_700_000_000
  const run = (...args) => {
    const date = `${(clock += 10)} +0000`
    execFileSync('git', ['-c', 'user.name=T', '-c', 'user.email=t@example.invalid', '-c', 'commit.gpgsign=false', '-c', 'tag.gpgsign=false', ...args], {
      cwd: dir,
      stdio: 'pipe',
      env: { ...process.env, GIT_AUTHOR_DATE: date, GIT_COMMITTER_DATE: date },
    })
  }
  try {
    run('init', '-q')
    run('commit', '-q', '--allow-empty', '-m', 'one')
    run('tag', 'v1')
    run('commit', '-q', '--allow-empty', '-m', 'two')
    run('tag', 'v2')
    run('commit', '-q', '--allow-empty', '-m', 'three')
    const out = await commits(dir)
    expect(out.from).toBe('v2')
    expect(out.commits.map((c) => c.subject)).toEqual(['three'])
    expect((await commits(dir, 'v1', 'v2')).commits.map((c) => c.subject)).toEqual(['two'])
    await expect(commits(dir, '--output=x')).rejects.toThrow(Refused)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}, 90_000)
