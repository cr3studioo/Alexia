// SPDX-License-Identifier: AGPL-3.0-only
import { git, Refused } from './git.js'

/** Release notes from the commits between two points of a repository. */

const MOST_COMMITS = 500

/** A ref the caller named, checked to be a commit and not an option. */
async function checked(path, ref) {
  const bad = () => new Refused(`There is no commit or tag called ${String(ref)} here.`)
  if (typeof ref !== 'string' || ref.startsWith('-') || ref.includes('..')) throw bad()
  const { code } = await git(['rev-parse', '--verify', '--quiet', `${ref}^{commit}`], path)
  if (code !== 0) throw bad()
}

/**
 * The commits after `from` up to `to`, newest first, merges left out. `from` defaults to the
 * newest tag `to` contains; with no tag at all, the whole history (the newest 500).
 */
export async function commits(path, from, to = 'HEAD') {
  await checked(path, to)
  let since = from
  if (since) await checked(path, since)
  else {
    const tags = await git(['for-each-ref', '--sort=-creatordate', '--count=1', `--merged=${to}`, '--format=%(refname)', 'refs/tags'], path)
    since = tags.stdout.trim() || undefined
  }
  const range = since ? `${since}..${to}` : to
  const { code, stdout } = await git(
    ['log', '--no-merges', `-${MOST_COMMITS}`, '--format=%h%x1f%s%x1f%b%x1f%an%x1f%at%x1e', range, '--'],
    path,
  )
  if (code !== 0) throw new Refused('Git could not list those commits.')
  const list = stdout
    .split('\x1e')
    .map((r) => r.trim())
    .filter(Boolean)
    .map((r) => {
      const [hash, subject, body, author, at] = r.split('\x1f')
      return { hash, subject, body, author, at: Number(at) * 1000 }
    })
  return { from: since?.replace(/^refs\/tags\//, ''), to, commits: list }
}

const ORDER = ['Breaking changes', 'Features', 'Fixes', 'Performance', 'Changes', 'Removed', 'Documentation', 'Other']
const TYPES = { feat: 'Features', fix: 'Fixes', perf: 'Performance', refactor: 'Changes', revert: 'Removed', docs: 'Documentation' }
const WORDS = {
  add: 'Features',
  fix: 'Fixes',
  remove: 'Removed',
  delete: 'Removed',
  drop: 'Removed',
  update: 'Changes',
  change: 'Changes',
  improve: 'Changes',
  refactor: 'Changes',
  rename: 'Changes',
  document: 'Documentation',
}
const CONVENTIONAL = /^([a-z]+)(?:\(([^)]*)\))?(!)?:\s*(.+)$/i

/** `[{title, items}]` in reading order, by Conventional Commit type, else by the first word. */
export function group(list) {
  const groups = new Map()
  for (const { hash, subject = '', body } of list) {
    const found = CONVENTIONAL.exec(subject)
    const breaking = Boolean(found?.[3]) || /^BREAKING[ -]CHANGE:/m.test(body ?? '')
    const word = subject.split(/\W/)[0].toLowerCase()
    const title = breaking ? 'Breaking changes' : ((found ? TYPES[found[1].toLowerCase()] : WORDS[word]) ?? 'Other')
    const text = found ? `${found[2] ? `${found[2]}: ` : ''}${found[4]}` : subject
    if (!groups.has(title)) groups.set(title, [])
    groups.get(title).push({ hash, text })
  }
  return ORDER.filter((title) => groups.has(title)).map((title) => ({ title, items: groups.get(title) }))
}

export function draft(groups, { version, date } = {}) {
  const head = `# ${version || 'Unreleased'}${date ? ` (${date})` : ''}`
  const parts = groups.map((g) => `## ${g.title}\n\n${g.items.map((i) => `- ${i.text} (${i.hash})`).join('\n')}`)
  return `${[head, ...(parts.length ? parts : ['No changes.'])].join('\n\n')}\n`
}
