// SPDX-License-Identifier: AGPL-3.0-only
import { execFile } from 'node:child_process'
import { accessSync, constants, statSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { delimiter, isAbsolute, join } from 'node:path'
import { Refused } from './git.js'

/**
 * The one way this plugin runs `gh`, with the owner's own login: a fixed list of commands, never a
 * shell. The token stays inside `gh`. Written against gh 2.97.0.
 */

const REPO = /^[A-Za-z0-9][A-Za-z0-9-]*\/[A-Za-z0-9._-]+$/

export function checkRepo(repo) {
  if (!REPO.test(String(repo))) throw new Refused('Give the repository as owner/name.')
  return String(repo)
}

export function checkNumber(value) {
  const n = Number(value)
  if (!Number.isSafeInteger(n) || n < 1) throw new Refused('Give the number.')
  return String(n)
}

const READS = new Set(['run list', 'run view', 'pr view', 'pr list', 'issue list', 'search prs', 'repo view', 'auth status'])
const WRITES = new Set(['pr comment', 'issue comment', 'pr edit', 'issue edit'])
/** `gh api` with a path and nothing else is a GET. */
const API = /^(user|repos\/[\w.-]+\/[\w.-]+\/(issues\/\d+(\/comments)?|deployments|deployments\/\d+\/statuses))(\?[\w=&]+)?$/

function findGh() {
  const name = process.platform === 'win32' ? 'gh.exe' : 'gh'
  for (const dir of (process.env.PATH ?? '').split(delimiter)) {
    if (!isAbsolute(dir)) continue
    const file = join(dir, name)
    try {
      accessSync(file, constants.X_OK)
      if (statSync(file).isFile()) return file
    } catch {
      // Not in this folder.
    }
  }
  return undefined
}

/** Run the real `gh`. `missing` when there is none. */
function spawnGh({ args, input, env }) {
  const file = findGh()
  if (!file) return Promise.resolve({ missing: true, code: 127, stdout: '', stderr: '' })
  return new Promise((resolve, reject) => {
    const child = execFile(
      file,
      args,
      { cwd: tmpdir(), env, shell: false, windowsHide: true, timeout: 60_000, maxBuffer: 32 * 1024 * 1024 },
      (error, stdout, stderr) => {
        if (error && typeof error.code !== 'number') return reject(new Refused('GitHub’s gh did not finish.'))
        resolve({ code: error ? error.code : 0, stdout, stderr })
      },
    )
    child.stdin.on('error', () => {})
    child.stdin.end(input ?? '')
  })
}

const INSTALL = 'GitHub’s gh is not installed. Install it from https://cli.github.com, then run `gh auth login`.'
const LOGIN = 'gh is not logged in to GitHub. Run `gh auth login` in a terminal.'

/** `gh` and `available` over one runner; the tests pass their own. */
export function createGh(run = spawnGh) {
  const exec = (args, input) =>
    run({ args, input, env: { ...process.env, GH_PROMPT_DISABLED: '1', GH_NO_UPDATE_NOTIFIER: '1' } })

  async function available() {
    const out = await exec(['auth', 'status'])
    return { installed: !out.missing, loggedIn: !out.missing && out.code === 0 }
  }

  /** Parsed JSON for `--json` and `api` calls, text otherwise. `write` allows the posting commands. */
  async function gh(args, { write = false, input } = {}) {
    const allowed =
      args[0] === 'api'
        ? args.length === 2 && API.test(args[1])
        : READS.has(`${args[0]} ${args[1]}`) || (write && WRITES.has(`${args[0]} ${args[1]}`))
    if (!allowed) throw new Refused(`gh ${String(args[0])} is not allowed like that.`)
    const out = await exec(args, input)
    if (out.missing) throw new Refused(INSTALL)
    if (out.code !== 0) {
      if (!(await available()).loggedIn) throw new Refused(LOGIN)
      const why = String(out.stderr).trim().split('\n')[0].slice(0, 200)
      throw new Refused(`GitHub did not do that${why ? `: ${why}` : '.'}`)
    }
    if (args[0] !== 'api' && !args.includes('--json')) return out.stdout
    try {
      return JSON.parse(out.stdout || 'null')
    } catch {
      throw new Refused('gh answered with something unreadable.')
    }
  }

  return { gh, available }
}

export const { gh, available } = createGh()

/** The owner/name of a github.com remote address, or null. */
export function githubName(remote) {
  const hit = /^(?:https?:\/\/|ssh:\/\/(?:git@)?|git@)github\.com(?::\d+)?[:/]([^/]+\/[^/]+?)(?:\.git)?\/?$/i.exec(String(remote ?? ''))
  return hit && REPO.test(hit[1]) ? hit[1] : null
}

const typed = (setting) =>
  String(setting ?? '')
    .split(/[\s,]+/)
    .filter((r) => REPO.test(r))

/** The setting's list, or else the github.com remotes of the repositories `rows` finds. */
export async function watched(setting, rows) {
  const list = typed(setting)
  return [...new Set(list.length ? list : (await rows()).map((r) => githubName(r.remote)).filter(Boolean))]
}

export async function comment(repo, number, body, run = gh) {
  if (!String(body ?? '').trim()) throw new Refused('Say what to write.')
  const [r, n] = [checkRepo(repo), checkNumber(number)]
  const kind = await kindOf(r, n, run)
  const url = await run([kind, 'comment', n, '-R', r, '--body-file', '-'], { write: true, input: String(body) })
  return String(url).trim()
}

export async function label(repo, number, add = [], remove = [], run = gh) {
  const [r, n] = [checkRepo(repo), checkNumber(number)]
  const flags = []
  for (const [flag, names] of [['--add-label', add], ['--remove-label', remove]]) {
    if (!names?.length) continue
    if (names.some((name) => !String(name).trim() || String(name).includes(','))) {
      throw new Refused('A label cannot be empty or hold a comma.')
    }
    flags.push(flag, names.join(','))
  }
  if (!flags.length) throw new Refused('Say which labels to add or remove.')
  await run([await kindOf(r, n, run), 'edit', n, '-R', r, ...flags], { write: true })
}

/** Issues and pull requests share numbers; GitHub says which one this is. */
async function kindOf(repo, number, run) {
  return (await run(['api', `repos/${repo}/issues/${number}`]))?.pull_request ? 'pr' : 'issue'
}
