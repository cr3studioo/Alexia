// SPDX-License-Identifier: AGPL-3.0-only
import { randomBytes, timingSafeEqual } from 'node:crypto'
import { existsSync, lstatSync, mkdirSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { dirname, isAbsolute, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'

/**
 * Claude Code's permission questions, answered by the owner (P7-22, DV-03).
 *
 * `claude -p` is started with `--permission-prompt-tool mcp__alexia__approve`. When it wants to
 * do something that needs permission it calls that tool on `approve-server.js`, a tiny MCP stdio
 * server it starts itself, and that server asks *this* plugin over a 127.0.0.1 socket that lives
 * for one job. The plugin asks the owner with `elicitation/create` — the hub puts it in the chat
 * the turn came from — and answers allow or deny.
 *
 * **Every way this can go wrong is deny.** A wrong token, a broken line, a throw in `decide`, an
 * elicitation the host does not offer, a decline, a cancel, no answer in time: each one is "no".
 * The only allow that does not come from the owner is the one `needsAsking` grants on purpose.
 */

/** The longest line either side may send: a Write of a big file is the large case. */
export const MAX_LINE = 256 * 1024

/** How long the host gives the owner (wire-protocol.md, Elicitation). */
export const ELICIT_WAIT = 100_000

/** Ours: a little over the host's, so its own `cancel` is what normally arrives. */
export const ASK_MS = ELICIT_WAIT + 10_000

/** How long a new connection has to send its token before it is closed. */
export const TOKEN_MS = 3_000

/** The one MCP tool name Claude Code is pointed at. */
export const PROMPT_TOOL = 'mcp__alexia__approve'

/** The MCP server Claude Code starts, by absolute path. */
export const SERVER_PATH = join(dirname(fileURLToPath(import.meta.url)), 'approve-server.js')

export const SAID_NO = 'The owner said no.'
export const NO_ANSWER = 'The owner did not answer in time, so it is not allowed.'
export const CANNOT_ASK = "I couldn't ask the owner."

const sameToken = (a, b) => {
  if (typeof a !== 'string' || typeof b !== 'string') return false
  const x = Buffer.from(a)
  const y = Buffer.from(b)
  return x.length === y.length && timingSafeEqual(x, y)
}

/**
 * Starts a 127.0.0.1 server on port 0 for one job. Resolves `{port, token, host, close}`.
 *
 * Each connection: first line `{"token"}`; then lines `{"id","tool","input"}`; each answered
 * `{"id","allow":bool,"message"?}`. Only a connection that has sent the right token takes the
 * one slot; once it is taken every other connection is closed. A connection that sends no right
 * token within {@link TOKEN_MS} is closed, so a silent stranger cannot hold the job's questions.
 * A line over {@link MAX_LINE} closes the connection; a wrong token closes it.
 *
 * `decide({tool, input})` resolves `{allow, message?}` or a boolean. Anything else, or a throw,
 * is deny.
 */
export function startApprovals({ decide, log = () => {} }) {
  const token = randomBytes(32).toString('hex')
  let open
  const waiting = new Set()
  const server = createServer((socket) => {
    if (open !== undefined) {
      log('A second connection to the approval socket was refused.')
      socket.destroy()
      return
    }
    waiting.add(socket)
    const late = setTimeout(() => {
      log('A connection to the approval socket sent no token in time, so it was closed.')
      socket.destroy()
    }, TOKEN_MS)
    late.unref()
    socket.on('close', () => {
      clearTimeout(late)
      waiting.delete(socket)
      if (open === socket) open = undefined
    })
    socket.on('error', () => {})
    socket.setEncoding('utf8')
    let trusted = false
    let buffer = ''

    const answer = (reply) => {
      if (!socket.destroyed) socket.write(JSON.stringify(reply) + '\n')
    }

    const line = (text) => {
      let message
      try {
        message = JSON.parse(text)
      } catch {
        socket.destroy()
        return
      }
      if (!trusted) {
        if (message === null || typeof message !== 'object' || !sameToken(message.token, token)) {
          log('The approval socket was given a wrong token, so it was closed.')
          socket.destroy()
          return
        }
        if (open !== undefined) {
          log('A second connection to the approval socket was refused.')
          socket.destroy()
          return
        }
        clearTimeout(late)
        waiting.delete(socket)
        open = socket
        for (const other of waiting) other.destroy()
        trusted = true
        return
      }
      if (message === null || typeof message !== 'object' || !('id' in message)) {
        socket.destroy()
        return
      }
      const { id, tool, input } = message
      void (async () => {
        let verdict
        try {
          verdict = await decide({ tool: String(tool ?? ''), input: input ?? {} })
        } catch (error) {
          log(`Deciding a permission question failed: ${String(error?.message ?? error)}`)
          verdict = { allow: false, message: CANNOT_ASK }
        }
        if (verdict === true) verdict = { allow: true }
        if (verdict === null || typeof verdict !== 'object' || verdict.allow !== true) {
          const message = typeof verdict?.message === 'string' && verdict.message !== '' ? verdict.message : SAID_NO
          answer({ id, allow: false, message })
          return
        }
        answer({ id, allow: true })
      })()
    }

    socket.on('data', (chunk) => {
      buffer += chunk
      let at
      while ((at = buffer.indexOf('\n')) !== -1) {
        const text = buffer.slice(0, at)
        buffer = buffer.slice(at + 1)
        if (Buffer.byteLength(text) > MAX_LINE) {
          socket.destroy()
          return
        }
        if (text.trim() !== '') line(text)
        if (socket.destroyed) return
      }
      if (Buffer.byteLength(buffer) > MAX_LINE) socket.destroy()
    })
  })

  return new Promise((resolveStart, rejectStart) => {
    server.once('error', rejectStart)
    server.listen({ host: '127.0.0.1', port: 0, exclusive: true }, () => {
      server.off('error', rejectStart)
      server.on('error', (error) => log(`The approval socket failed: ${error.message}`))
      const { port, address } = server.address()
      resolveStart({
        port,
        token,
        host: address,
        close: () =>
          new Promise((done) => {
            open?.destroy()
            for (const socket of waiting) socket.destroy()
            server.close(() => done())
          }),
      })
    })
  })
}

const clip = (text, n) => {
  const s = String(text ?? '')
  return s.length <= n ? s : s.slice(0, n - 1) + '…'
}

const compact = (value) => {
  try {
    return JSON.stringify(value) ?? ''
  } catch {
    return String(value)
  }
}

const lines = (text) => String(text ?? '').split(/\r?\n/)

/** Up to 20 lines: what goes and what comes, `-` and `+`, as a diff reads. */
function diffExcerpt(tool, input) {
  const out = []
  const edits =
    tool === 'Write' ? [{ new_string: input.content }]
    : tool === 'MultiEdit' && Array.isArray(input.edits) ? input.edits
    : [input]
  for (const edit of edits) {
    if (edit?.old_string !== undefined && String(edit.old_string) !== '') out.push(...lines(edit.old_string).map((l) => `- ${l}`))
    if (edit?.new_string !== undefined) out.push(...lines(edit.new_string).map((l) => `+ ${l}`))
    if (out.length > 20) break
  }
  const shown = out.slice(0, 20)
  if (out.length > 20) shown.push('…')
  return shown.join('\n')
}

const EDITS = new Set(['Edit', 'Write', 'MultiEdit', 'NotebookEdit'])

/**
 * The owner's question: `Claude Code wants to <verb> <target>.\n<detail ≤ 600 chars>\nAllow?`
 *
 * Bash → "run" + the command; Edit/Write/MultiEdit → "change" + the path (and a 20-line diff
 * excerpt); WebFetch → "open" + the URL; anything else → "use <tool>" + compact JSON.
 */
export function question(tool, input) {
  const i = input !== null && typeof input === 'object' ? input : {}
  let head
  let detail
  if (tool === 'Bash') {
    head = `run ${clip(i.command, 400)}`
    detail = i.description ?? ''
  } else if (EDITS.has(tool)) {
    head = `change ${i.file_path ?? i.notebook_path ?? i.path ?? '(no path given)'}`
    detail = tool === 'NotebookEdit' ? clip(i.new_source, 600) : diffExcerpt(tool, i)
  } else if (tool === 'WebFetch') {
    head = `open ${clip(i.url, 400)}`
    detail = i.prompt ?? ''
  } else {
    head = `use ${tool || 'a tool'}`
    detail = compact(input)
  }
  const said = clip(detail, 600)
  return `Claude Code wants to ${head}.\n${said === '' ? '' : said + '\n'}Allow?`
}

/** Every path a tool's input names, as far as we can tell. */
function pathsOf(input) {
  const i = input !== null && typeof input === 'object' ? input : {}
  const found = []
  for (const key of ['file_path', 'notebook_path', 'path']) if (typeof i[key] === 'string' && i[key] !== '') found.push(i[key])
  if (Array.isArray(i.edits)) for (const e of i.edits) if (typeof e?.file_path === 'string') found.push(e.file_path)
  return found
}

/**
 * The real path, or the real path of the nearest folder that exists with the rest joined on.
 * `undefined` when it cannot be placed: a part that does not resolve but is there (a dangling
 * link, a link chain ending nowhere) or any error but "not there". A dangling `dir/link` to
 * `~/.config/autostart/x.desktop` is not inside `dir`, so it is asked about.
 */
function real(p) {
  let head = resolve(p)
  const rest = []
  for (;;) {
    try {
      return join(realpathSync.native(head), ...rest)
    } catch {
      try {
        lstatSync(head)
        return undefined
      } catch (error) {
        if (error?.code !== 'ENOENT') return undefined
      }
      const up = dirname(head)
      if (up === head) return undefined
      rest.unshift(head.slice(up.length).replace(/^[\\/]+/, ''))
      head = up
    }
  }
}

/** cmd.exe metacharacters, space included: each gets a caret (cross-spawn's set). */
const CMD_META = /([()\][%!^"`<>&|;, *?])/g

/**
 * One argument for `cmd.exe /d /s /c` (spawn's `shell: true` on Windows): quoted for the
 * program's own parser, then every character in CMD_META caret-escaped. For a `.cmd`/`.bat`
 * target the escaping is done twice, because the batch file's `%*` is parsed by cmd again
 * (BatBadBut). The tests send `& | < > ( ) ^ % !`, quotes, spaces and a trailing backslash
 * through a node program and through a `.cmd` shim and get them back unchanged.
 */
export function cmdArg(arg, shim = false) {
  const quoted = `"${String(arg).replace(/(\\*)"/g, '$1$1\\"').replace(/(\\*)$/, '$1$1')}"`
  const once = quoted.replace(CMD_META, '^$1')
  return shim ? once.replace(CMD_META, '^$1') : once
}

/** Where cmd.exe would find a bare `command` on the PATH (not the current folder), or undefined. */
function onPath(command) {
  if (/[\\/]/.test(command)) return command
  const exts = /\.[^.]+$/.test(command) ? [''] : (process.env.PATHEXT || '.COM;.EXE;.BAT;.CMD').split(';').filter(Boolean)
  for (const dir of (process.env.PATH ?? '').split(';').filter(Boolean)) {
    for (const ext of exts) {
      const file = join(dir, command + ext)
      try {
        if (lstatSync(file).isFile()) return file
      } catch {
        // not here
      }
    }
  }
  return undefined
}

/**
 * The `[file, args]` to give `spawn(…, { shell: true })`. On Windows Node joins them raw into
 * `cmd /d /s /c "…"`, so the program itself is caret-escaped too (no quotes, the way cross-spawn
 * escapes a command): a folder like `C:\tools\a&calc` or `First Last` stays one path. A bare
 * name is looked up on the PATH first, so the escaping matches what actually runs.
 * @param {string} command
 * @param {string[]} args
 * @returns {[string, string[]]}
 */
export function forCmd(command, args, platform = process.platform) {
  if (platform !== 'win32') return [command, args]
  const file = onPath(command) ?? command
  const shim = /\.(cmd|bat)$/i.test(file)
  return [file.replace(CMD_META, '^$1'), args.map((a) => cmdArg(a, shim))]
}

/**
 * Paths we will not try to place, so they count as outside: `~` (Claude Code expands it to the
 * home folder), a drive-relative `C:x`, and on macOS/Linux anything written the Windows way.
 */
const unplaceable = (p) =>
  /^~/.test(p) || /^[A-Za-z]:(?![\\/])/.test(p) || (process.platform !== 'win32' && /^([A-Za-z]:|\\)/.test(p))

/** True when `p` (relative to `dir` if relative) is `dir` or inside it, links followed. */
export function inside(p, dir) {
  if (typeof dir !== 'string' || dir === '' || typeof p !== 'string' || p === '' || unplaceable(p)) return false
  const base = real(dir)
  const target = real(isAbsolute(p) ? p : join(dir, p))
  if (base === undefined || target === undefined || !isAbsolute(base) || !isAbsolute(target)) return false
  const fold = (s) => (process.platform === 'win32' || process.platform === 'darwin' ? s.toLowerCase() : s)
  const rel = relative(fold(base), fold(target))
  return rel === '' || (!rel.startsWith('..' + sep) && rel !== '..' && !isAbsolute(rel))
}

/**
 * Policy before asking. `never` asks nothing (no permission tool is set up then anyway).
 * `edits_and_commands` asks everything. `commands`: a file edit whose every path is inside the
 * job's dir is allowed without asking; anything else is asked. Anything touching a path outside
 * the dir is always asked, whatever the mode.
 */
export function needsAsking(tool, input, { askMe, dir }) {
  const paths = pathsOf(input)
  if (paths.some((p) => !inside(p, dir))) return true
  if (askMe === 'never') return false
  if (askMe === 'commands' && EDITS.has(tool) && paths.length > 0) return false
  return true
}

const isTimeout = (error) => error?.code === -32001 || /timed? ?out/i.test(String(error?.message ?? ''))

/**
 * Ask the owner one yes/no question. Resolves `'yes'` only on an accepted form whose one field
 * is `true`. Otherwise `'no'`, `'cancel'`, `'timeout'` or `'unavailable'`. Never throws.
 */
export async function ask(elicit, message, { ms = ASK_MS } = {}) {
  if (typeof elicit !== 'function') return 'unavailable'
  let timer
  const late = new Promise((done) => {
    timer = setTimeout(() => done('timeout'), ms)
  })
  const asked = (async () => {
    try {
      const answer = await elicit(
        {
          mode: 'form',
          message,
          requestedSchema: {
            type: 'object',
            properties: { allow: { type: 'boolean', title: 'Allow it', description: 'Yes lets Claude Code do this one thing.', default: false } },
            required: ['allow'],
          },
        },
        { timeout: ms },
      )
      if (answer?.action === 'accept') return answer.content?.allow === true ? 'yes' : 'no'
      if (answer?.action === 'decline') return 'no'
      if (answer?.action === 'cancel') return 'cancel'
      return 'unavailable'
    } catch (error) {
      return isTimeout(error) ? 'timeout' : 'unavailable'
    }
  })()
  try {
    return await Promise.race([asked, late])
  } finally {
    clearTimeout(timer)
  }
}

const WHY = { no: SAID_NO, cancel: NO_ANSWER, timeout: NO_ANSWER, unavailable: CANNOT_ASK }

/** `decide` for {@link startApprovals}: policy first, then the owner. */
export function decider({ askMe, dir, elicit, ms = ASK_MS }) {
  return async ({ tool, input }) => {
    if (!needsAsking(tool, input, { askMe, dir })) return { allow: true }
    const said = await ask(elicit, question(tool, input), { ms })
    return said === 'yes' ? { allow: true } : { allow: false, message: WHY[said] ?? CANNOT_ASK }
  }
}

/** The `--mcp-config` file's contents. The token and port reach the child through env only. */
export function mcpConfig({ node, port, token }) {
  return {
    mcpServers: {
      alexia: {
        command: node,
        args: [SERVER_PATH],
        env: { ALEXIA_APPROVE_PORT: String(port), ALEXIA_APPROVE_TOKEN: token },
      },
    },
  }
}

const safeJob = (job) => String(job ?? '').replace(/[^A-Za-z0-9_-]/g, '').slice(0, 64) || randomBytes(8).toString('hex')

/**
 * One `code.task` job with its approvals around it. With `askMe` = `never`, `run([])` exactly as
 * before. Otherwise: the socket, `<cacheDir>/mcp-<job>.json`, `run([...flags])`, and — however
 * the run ends — the file deleted and the socket closed.
 */
export async function withApprovals({ askMe, dir, cacheDir, job, elicit, node = process.execPath, ms, log }, run) {
  if (askMe === 'never') return run([])
  if (typeof cacheDir !== 'string' || cacheDir === '') throw new Error("There is nowhere to keep Claude Code's approval settings, so it was not started.")
  const approvals = await startApprovals({ decide: decider({ askMe, dir, elicit, ms }), log })
  const file = join(cacheDir, `mcp-${safeJob(job)}.json`)
  try {
    mkdirSync(cacheDir, { recursive: true })
    writeFileSync(file, JSON.stringify(mcpConfig({ node, port: approvals.port, token: approvals.token })), { mode: 0o600 })
    return await run(['--mcp-config', file, '--permission-prompt-tool', PROMPT_TOOL])
  } finally {
    try {
      if (existsSync(file)) rmSync(file, { force: true })
    } finally {
      await approvals.close()
    }
  }
}
