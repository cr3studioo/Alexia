// SPDX-License-Identifier: AGPL-3.0-only
import { spawn } from 'node:child_process'
import { statSync } from 'node:fs'
import { realpath } from 'node:fs/promises'
import { delimiter, isAbsolute, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'

/** Finding the programs, checking the folder, and running a child. */

const isFile = (path) => {
  try {
    return statSync(path).isFile()
  } catch {
    return false
  }
}

/** What the owner pointed at, or `name` on the PATH. `null` when it is not there. */
export function program(name, setting, env = process.env, platform = process.platform) {
  const said = String(setting ?? '').trim()
  if (said !== '') return isFile(said) ? said : null
  // Windows cannot start the extensionless shell script npm puts beside the `.cmd`.
  const exts = platform === 'win32' ? ['.exe', '.cmd', '.bat'] : ['']
  for (const dir of (env.PATH ?? env.Path ?? '').split(delimiter)) {
    if (!isAbsolute(dir)) continue
    for (const ext of exts) {
      const file = join(dir, name + ext)
      if (isFile(file)) return file
    }
  }
  return null
}

/** The real folder for `dir` (or `fallback` when empty), only if it is inside an MCP root. */
export async function scopedDir(dir, fallback, roots) {
  const said = String(dir ?? '').trim() || String(fallback ?? '').trim()
  if (said === '') throw new Error('No project folder is set, so there is nowhere for it to work.')
  if (!isAbsolute(said)) throw new Error('Give the full path of the folder.')
  const real = await realpath(said).catch(() => {
    throw new Error(`${said} is not there.`)
  })
  if (!statSync(real).isDirectory()) throw new Error(`${said} is not a folder.`)
  const fold = (p) => (process.platform === 'win32' ? p.toLowerCase() : p)
  for (const root of roots ?? []) {
    const uri = String(root?.uri ?? root)
    let path = uri
    try {
      if (uri.startsWith('file:')) path = fileURLToPath(uri)
    } catch {
      continue
    }
    if (!isAbsolute(path)) continue
    const rel = relative(fold(await realpath(path).catch(() => resolve(path))), fold(real))
    if (rel !== '..' && !rel.startsWith(`..${sep}`) && !isAbsolute(rel)) return real
  }
  throw new Error(`${said} is outside the folders you opened.`)
}

const META = /([()\][%!^"`<>&|;, *?])/g

/** One argument for `cmd.exe`, escaped twice because a batch file's `%*` is parsed again (as in claude-code). */
function cmdArg(arg) {
  // cmd.exe ends the command at a newline, so a shim cannot be given one.
  const line = String(arg).replace(/[\r\n]+/g, ' ')
  const quoted = `"${line.replace(/(\\*)"/g, '$1$1\\"').replace(/(\\*)$/, '$1$1')}"`
  return quoted.replace(META, '^$1').replace(META, '^$1')
}

function killTree(child) {
  if (process.platform === 'win32') {
    spawn('taskkill', ['/pid', String(child.pid), '/T', '/F'], { stdio: 'ignore', windowsHide: true }).on('error', () => child.kill())
    return
  }
  try {
    process.kill(-child.pid, 'SIGKILL')
  } catch {
    child.kill('SIGKILL')
  }
}

/**
 * Run a program to its end: `input` on stdin, each stdout line to `onLine`.
 * Resolves `{ code, stdout, stderr }`; rejects on a spawn error, a timeout or a cancel.
 */
export function exec(command, args, { cwd, env, input = '', timeoutMs = 60_000, signal, onLine } = {}) {
  return new Promise((done, fail) => {
    if (signal?.aborted) return fail(new Error('It was cancelled.'))
    const shim = process.platform === 'win32' && /\.(cmd|bat)$/i.test(command)
    const child = spawn(shim ? command.replace(META, '^$1') : command, shim ? args.map(cmdArg) : args, {
      cwd,
      env,
      shell: shim,
      windowsHide: true,
      // Its own process group, so the whole tree can be signalled.
      detached: process.platform !== 'win32',
      stdio: ['pipe', 'pipe', 'pipe'],
    })
    let stdout = ''
    let stderr = ''
    let rest = ''
    let stopped
    const stop = (why) => {
      stopped = why
      killTree(child)
    }
    const minutes = Math.max(1, Math.round(timeoutMs / 60_000))
    const timer = setTimeout(() => stop(`It did not finish within ${minutes} minutes, so it was stopped.`), timeoutMs)
    const cancel = () => stop('It was cancelled.')
    signal?.addEventListener('abort', cancel, { once: true })
    const end = () => {
      clearTimeout(timer)
      signal?.removeEventListener('abort', cancel)
    }
    child.stdout.setEncoding('utf8')
    child.stderr.setEncoding('utf8')
    child.stdout.on('data', (chunk) => {
      stdout += chunk
      if (!onLine) return
      const lines = (rest + chunk).split('\n')
      rest = lines.pop()
      lines.forEach((line) => onLine(line))
    })
    child.stderr.on('data', (chunk) => (stderr = (stderr + chunk).slice(-4000)))
    child.on('error', (error) => {
      end()
      fail(new Error(`Could not run ${command}: ${error.message}`))
    })
    child.on('close', (code) => {
      end()
      if (stopped) return fail(new Error(stopped))
      if (rest) onLine?.(rest)
      done({ code, stdout, stderr })
    })
    // A program that exits without reading must not take the plugin down with EPIPE.
    child.stdin.on('error', () => {})
    child.stdin.end(input)
  })
}
