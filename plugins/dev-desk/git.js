// SPDX-License-Identifier: AGPL-3.0-only
import { execFile } from 'node:child_process'
import { accessSync, constants, statSync } from 'node:fs'
import { delimiter, isAbsolute, join } from 'node:path'

/** The one way this plugin runs git: read-only subcommands, a fixed binary, never a shell. */

/** A refusal that carries a sentence the owner can read. */
export class Refused extends Error {}

/** git by absolute path, resolved once: on Windows a bare name is looked for in the repository first. */
function findGit() {
  const name = process.platform === 'win32' ? 'git.exe' : 'git'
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

const GIT = findGit()

/**
 * Which subcommands may run, and what each one's arguments must look like: several of them
 * write when given other arguments (`tag v1`, `remote add`, `diff --output=file`).
 */
export const ALLOWED = {
  'rev-parse': () => true,
  status: (args) => args.includes('--porcelain=v2') && args.includes('--branch'),
  log: () => true,
  diff: (args) => args.includes('--stat'),
  tag: (args) => args.every((a) => a === '--list' || a === '-l' || a.startsWith('--sort=')),
  remote: (args) => args.length === 1 && args[0] === '-v',
  'for-each-ref': () => true,
}

/** Options that write a file or run a program named by the repository's own configuration. */
const NEVER = /^--(output|ext-diff|textconv|show-signature)(=|$)/

/** A repository's configuration can name programs for git to run; these switch that off. */
const SAFE = ['-c', 'core.quotepath=off', '-c', 'core.fsmonitor=false', '-c', 'log.showSignature=false', '--no-pager']

export async function git(args, cwd) {
  const [command, ...rest] = args
  if (!Object.hasOwn(ALLOWED, command) || rest.some((a) => NEVER.test(a)) || !ALLOWED[command](rest)) {
    throw new Refused(`This only reads repositories: git ${String(command)} is not allowed like that.`)
  }
  if (!GIT) throw new Refused('Git is not installed on this computer.')
  const env = { ...process.env, GIT_TERMINAL_PROMPT: '0', GIT_OPTIONAL_LOCKS: '0' }
  // Inherited, these would point git at some other repository than `cwd`.
  for (const key of ['GIT_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE']) delete env[key]
  const guard = command === 'diff' || command === 'log' ? ['--no-ext-diff', '--no-textconv'] : []
  return new Promise((resolve, reject) => {
    execFile(
      GIT,
      [...SAFE, command, ...guard, ...rest],
      { cwd, env, shell: false, windowsHide: true, timeout: 30_000, maxBuffer: 16 * 1024 * 1024 },
      (error, stdout) => {
        if (error && typeof error.code !== 'number') return reject(new Refused('Git did not finish reading that repository.'))
        resolve({ code: error ? error.code : 0, stdout })
      },
    )
  })
}
