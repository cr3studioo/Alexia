// SPDX-License-Identifier: AGPL-3.0-only
import { spawn } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { connect, createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, describe, expect, test } from 'vitest'
import {
  CANNOT_ASK,
  MAX_LINE,
  NO_ANSWER,
  PROMPT_TOOL,
  SAID_NO,
  SERVER_PATH,
  TOKEN_MS,
  cmdArg,
  decider,
  forCmd,
  needsAsking,
  question,
  startApprovals,
  withApprovals,
} from '../approve.js'

const SLOW = 60_000

const cleanup = []
afterEach(async () => {
  while (cleanup.length > 0) await cleanup.pop()()
})

function tempDir() {
  const dir = mkdtempSync(join(tmpdir(), 'alexia-cc-'))
  cleanup.push(() => rmSync(dir, { recursive: true, force: true }))
  return dir
}

async function approvals(decide) {
  const a = await startApprovals({ decide })
  cleanup.push(() => a.close())
  return a
}

/** A plugin-side client: what approve-server.js does, by hand. */
function client(port) {
  const socket = connect({ host: '127.0.0.1', port })
  socket.setEncoding('utf8')
  const replies = []
  const waiting = []
  let buffer = ''
  let closed = false
  const closedP = new Promise((done) => socket.on('close', () => ((closed = true), done())))
  socket.on('error', () => {})
  socket.on('data', (chunk) => {
    buffer += chunk
    let at
    while ((at = buffer.indexOf('\n')) !== -1) {
      const reply = JSON.parse(buffer.slice(0, at))
      buffer = buffer.slice(at + 1)
      const w = waiting.shift()
      if (w) w(reply)
      else replies.push(reply)
    }
  })
  cleanup.push(() => socket.destroy())
  const ready = new Promise((done) => socket.on('connect', done))
  return {
    ready,
    send: async (obj) => {
      await ready
      socket.write((typeof obj === 'string' ? obj : JSON.stringify(obj)) + '\n')
    },
    next: () => (replies.length > 0 ? Promise.resolve(replies.shift()) : new Promise((done) => waiting.push(done))),
    closed: () => closedP,
    isClosed: () => closed,
  }
}

/** One question through a real socket and `decider`, the way a job asks it. */
async function askThrough(elicit, { ms, tool = 'Bash', input = { command: 'rm -rf build' }, askMe = 'edits_and_commands', dir } = {}) {
  const a = await approvals(decider({ askMe, dir: dir ?? tempDir(), elicit, ms }))
  const c = client(a.port)
  await c.send({ token: a.token })
  await c.send({ id: 7, tool, input })
  return c.next()
}

const owner = (answer) => {
  const asked = []
  const elicit = async (params, options) => {
    asked.push({ params, options })
    return typeof answer === 'function' ? answer(params) : answer
  }
  return { elicit, asked }
}

describe('the approval socket', () => {
  test('wrong_token_closes', async () => {
    let decided = 0
    const a = await approvals(async () => (decided++, { allow: true }))
    const c = client(a.port)
    await c.send({ token: 'not-' + a.token })
    await c.send({ id: 1, tool: 'Bash', input: { command: 'ls' } })
    await c.closed()
    expect(c.isClosed()).toBe(true)
    expect(decided).toBe(0)

    // No token line at all, a question first: closed, nothing decided.
    const d = client(a.port)
    await d.send({ id: 1, tool: 'Bash', input: { command: 'ls' } })
    await d.closed()
    expect(decided).toBe(0)
  })

  test('binds_127_0_0_1_only', async () => {
    const a = await approvals(async () => ({ allow: false }))
    expect(a.host).toBe('127.0.0.1')
    expect(a.port).toBeGreaterThan(0)
    expect(a.token).toMatch(/^[0-9a-f]{64}$/)
    // The source says so too, rather than leaving it to a default.
    expect(readFileSync(new URL('../approve.js', import.meta.url), 'utf8')).toContain("host: '127.0.0.1'")
  })

  test('one connection at a time, and a line too long closes it', async () => {
    const a = await approvals(async () => ({ allow: true }))
    const first = client(a.port)
    await first.send({ token: a.token })
    const second = client(a.port)
    await second.ready
    await second.closed()
    expect(first.isClosed()).toBe(false)

    await first.send({ id: 1, tool: 'Write', input: { file_path: 'x', content: 'y'.repeat(MAX_LINE + 10) } })
    await first.closed()
  })

  test(
    'a silent connection neither holds the slot nor lasts',
    async () => {
      const a = await approvals(async () => ({ allow: true }))
      // Alone, it is closed once its time to send a token is up.
      const alone = client(a.port)
      await alone.ready
      const started = Date.now()
      await alone.closed()
      expect(Date.now() - started).toBeGreaterThanOrEqual(TOKEN_MS - 200)

      // First in, saying nothing: the real approve-server still gets its question answered.
      const silent = client(a.port)
      await silent.ready
      const s = mcpServer({ ALEXIA_APPROVE_PORT: String(a.port), ALEXIA_APPROVE_TOKEN: a.token })
      expect(await s.approve({ tool_name: 'Bash', input: { command: 'ls' } })).toEqual({ behavior: 'allow', updatedInput: { command: 'ls' } })
      await silent.closed()
    },
    SLOW,
  )

  test('a throw in decide is deny', async () => {
    const a = await approvals(async () => {
      throw new Error('boom')
    })
    const c = client(a.port)
    await c.send({ token: a.token })
    await c.send({ id: 'q', tool: 'Bash', input: { command: 'ls' } })
    expect(await c.next()).toEqual({ id: 'q', allow: false, message: CANNOT_ASK })
  })
})

describe('the owner answers', () => {
  test('allow_on_accept', async () => {
    const { elicit, asked } = owner({ action: 'accept', content: { allow: true } })
    expect(await askThrough(elicit)).toEqual({ id: 7, allow: true })
    expect(asked).toHaveLength(1)
    const { params } = asked[0]
    expect(params.mode).toBe('form')
    expect(params.message).toBe('Claude Code wants to run rm -rf build.\nAllow?')
    expect(Object.keys(params.requestedSchema.properties)).toEqual(['allow'])
    expect(params.requestedSchema.properties.allow.type).toBe('boolean')

    // Accepted, but without the yes: that is not an allow.
    const half = owner({ action: 'accept', content: { allow: false } })
    expect(await askThrough(half.elicit)).toEqual({ id: 7, allow: false, message: SAID_NO })
    const empty = owner({ action: 'accept' })
    expect((await askThrough(empty.elicit)).allow).toBe(false)
  })

  test('deny_on_decline', async () => {
    const { elicit } = owner({ action: 'decline' })
    expect(await askThrough(elicit)).toEqual({ id: 7, allow: false, message: SAID_NO })
  })

  test('deny_on_cancel_and_timeout', async () => {
    const cancel = owner({ action: 'cancel' })
    expect(await askThrough(cancel.elicit)).toEqual({ id: 7, allow: false, message: NO_ANSWER })

    // Nobody answers: our own clock says no.
    const never = owner(() => new Promise(() => {}))
    expect(await askThrough(never.elicit, { ms: 200 })).toEqual({ id: 7, allow: false, message: NO_ANSWER })

    // The SDK's own timeout, thrown.
    const thrown = owner(() => {
      throw Object.assign(new Error('Request timed out'), { code: -32001 })
    })
    expect(await askThrough(thrown.elicit)).toEqual({ id: 7, allow: false, message: NO_ANSWER })

    // An answer that is not an answer at all.
    const odd = owner({ action: 'maybe' })
    expect((await askThrough(odd.elicit)).allow).toBe(false)
  })

  test('deny_when_elicitation_not_offered', async () => {
    expect(await askThrough(undefined)).toEqual({ id: 7, allow: false, message: CANNOT_ASK })
    const refuse = owner(() => {
      throw Object.assign(new Error('Client does not support form elicitation.'), { code: 'CapabilityNotSupported' })
    })
    expect(await askThrough(refuse.elicit)).toEqual({ id: 7, allow: false, message: CANNOT_ASK })
  })
})

describe('the question', () => {
  test('bash_question_shows_command', () => {
    expect(question('Bash', { command: 'git push --force', description: 'Push the branch' })).toBe(
      'Claude Code wants to run git push --force.\nPush the branch\nAllow?',
    )
  })

  test('edit_question_shows_path_and_diff_excerpt', () => {
    const q = question('Edit', { file_path: 'src/main.rs', old_string: 'let a = 1;', new_string: 'let a = 2;' })
    expect(q).toBe('Claude Code wants to change src/main.rs.\n- let a = 1;\n+ let a = 2;\nAllow?')

    const long = Array.from({ length: 50 }, (_, i) => `line ${i}`).join('\n')
    const w = question('Write', { file_path: '/tmp/x.txt', content: long })
    expect(w.startsWith('Claude Code wants to change /tmp/x.txt.\n+ line 0\n')).toBe(true)
    const body = w.split('\n').slice(1, -1)
    expect(body.filter((l) => l.startsWith('+ '))).toHaveLength(20)
    expect(w).not.toContain('line 20')
    expect(w.endsWith('\nAllow?')).toBe(true)

    const m = question('MultiEdit', { file_path: 'a.js', edits: [{ old_string: 'x', new_string: 'y' }, { old_string: 'p', new_string: 'q' }] })
    expect(m).toBe('Claude Code wants to change a.js.\n- x\n+ y\n- p\n+ q\nAllow?')

    // The detail never runs past 600 characters.
    const wide = question('Write', { file_path: 'w', content: 'z'.repeat(5000) })
    expect(wide.split('\n').slice(1, -1).join('\n').length).toBeLessThanOrEqual(600)
  })

  test('other tools: open a URL, or use a tool with its input', () => {
    expect(question('WebFetch', { url: 'https://example.com', prompt: 'read it' })).toBe('Claude Code wants to open https://example.com.\nread it\nAllow?')
    expect(question('mcp__x__y', { a: 1 })).toBe('Claude Code wants to use mcp__x__y.\n{"a":1}\nAllow?')
  })
})

describe('the policy', () => {
  test('commands_mode_allows_edits_inside_dir', async () => {
    const dir = tempDir()
    const opts = { askMe: 'commands', dir }
    expect(needsAsking('Edit', { file_path: join(dir, 'src', 'new.js') }, opts)).toBe(false)
    expect(needsAsking('Write', { file_path: 'relative/new.js' }, opts)).toBe(false)
    expect(needsAsking('MultiEdit', { file_path: join(dir, 'a.js'), edits: [] }, opts)).toBe(false)
    expect(needsAsking('Bash', { command: 'ls' }, opts)).toBe(true)
    expect(needsAsking('WebFetch', { url: 'https://example.com' }, opts)).toBe(true)
    expect(needsAsking('Edit', {}, opts)).toBe(true)
    // The default mode asks about edits too.
    expect(needsAsking('Edit', { file_path: join(dir, 'a.js') }, { askMe: 'edits_and_commands', dir })).toBe(true)

    // End to end: the owner is not asked, and it is allowed.
    const { elicit, asked } = owner({ action: 'decline' })
    expect(await askThrough(elicit, { askMe: 'commands', dir, tool: 'Edit', input: { file_path: join(dir, 'a.js') } })).toEqual({ id: 7, allow: true })
    expect(asked).toHaveLength(0)
  })

  test('outside_dir_always_asked', async () => {
    const dir = tempDir()
    for (const askMe of ['commands', 'edits_and_commands', 'never']) {
      const opts = { askMe, dir }
      expect(needsAsking('Edit', { file_path: join(dir, '..', 'elsewhere.js') }, opts)).toBe(true)
      expect(needsAsking('Write', { file_path: '../escape.txt' }, opts)).toBe(true)
      expect(needsAsking('Edit', { file_path: join(tmpdir(), 'other', 'x.js') }, opts)).toBe(true)
      expect(needsAsking('Read', { file_path: join(dir + '-sibling', 'x') }, opts)).toBe(true)
      expect(needsAsking('MultiEdit', { file_path: join(dir, 'ok.js'), edits: [{ file_path: '/etc/passwd' }] }, opts)).toBe(true)
    }
    expect(needsAsking('Edit', { file_path: 'x.js' }, { askMe: 'commands', dir: '' })).toBe(true)

    // Claude Code expands ~ to the home folder, so ~ is never the job's dir.
    const commands = { askMe: 'commands', dir }
    expect(needsAsking('Edit', { file_path: '~/.bashrc' }, commands)).toBe(true)
    expect(needsAsking('Write', { file_path: '~\\x' }, commands)).toBe(true)
    expect(needsAsking('Write', { file_path: '~' }, commands)).toBe(true)
    // A relative walk out, even one that starts inside.
    expect(needsAsking('Write', { file_path: 'src/../../escape.txt' }, commands)).toBe(true)
    // Another drive, a drive-relative path, and a UNC share.
    const drive = /^[A-Za-z]:/.test(dir) && dir[0].toUpperCase() === 'Z' ? 'Y' : 'Z'
    expect(needsAsking('Edit', { file_path: `${drive}:\\x.js` }, commands)).toBe(true)
    expect(needsAsking('Edit', { file_path: `${drive}:x.js` }, commands)).toBe(true)
    expect(needsAsking('Edit', { file_path: '\\\\server\\share\\x.js' }, commands)).toBe(true)

    const { elicit, asked } = owner({ action: 'decline' })
    const reply = await askThrough(elicit, { askMe: 'commands', dir, tool: 'Edit', input: { file_path: '../out.js' } })
    expect(reply).toEqual({ id: 7, allow: false, message: SAID_NO })
    expect(asked).toHaveLength(1)
  })
})

/** A folder link at `path` to `target` (which may not exist). Windows without the right: a junction. */
function folderLink(target, path) {
  try {
    symlinkSync(target, path, 'dir')
    return true
  } catch (error) {
    if (error?.code !== 'EPERM') throw error
  }
  try {
    symlinkSync(target, path, 'junction')
    return true
  } catch {
    return false
  }
}

describe('links that lead nowhere', () => {
  test('dangling_link_inside_pointing_outside_is_asked', (ctx) => {
    const dir = tempDir()
    const away = tempDir()
    // Like ~/.config/autostart/x.desktop: outside, and not there yet.
    if (!folderLink(join(away, 'autostart'), join(dir, 'link'))) ctx.skip('cannot make a symlink or a junction here')
    const commands = { askMe: 'commands', dir }
    expect(needsAsking('Write', { file_path: join(dir, 'link') }, commands)).toBe(true)
    expect(needsAsking('Write', { file_path: join(dir, 'link', 'x.desktop') }, commands)).toBe(true)
    expect(needsAsking('Write', { file_path: 'link/x.desktop' }, commands)).toBe(true)
  })

  test('dangling_link_chain_is_asked', (ctx) => {
    const dir = tempDir()
    const away = tempDir()
    if (!folderLink(join(away, 'nowhere'), join(dir, 'b')) || !folderLink(join(dir, 'b'), join(dir, 'a'))) ctx.skip('cannot make a symlink or a junction here')
    const commands = { askMe: 'commands', dir }
    expect(needsAsking('Write', { file_path: join(dir, 'a') }, commands)).toBe(true)
    expect(needsAsking('Write', { file_path: join(dir, 'a', 'x.desktop') }, commands)).toBe(true)
    expect(needsAsking('Edit', { file_path: 'a/deep/x.js' }, commands)).toBe(true)
  })

  test('new_file_inside_is_still_inside', () => {
    const dir = tempDir()
    mkdirSync(join(dir, 'src'))
    const commands = { askMe: 'commands', dir }
    expect(needsAsking('Write', { file_path: join(dir, 'src', 'new.js') }, commands)).toBe(false)
    expect(needsAsking('Write', { file_path: join(dir, 'not', 'yet', 'there.js') }, commands)).toBe(false)
    expect(needsAsking('Write', { file_path: 'fresh.js' }, commands)).toBe(false)
  })
})

describe('arguments through cmd.exe', () => {
  const nasty = ['C:\\cache & dir\\%PATH%\\a&b', '%USERPROFILE%', 'x^y!z', '(a)|<b>', 'say "hi"', 'C:\\trailing\\', '-p']

  test('cmd_arg_escapes_every_metacharacter', () => {
    expect(cmdArg('C:\\a&b%PATH%')).toBe('^"C:\\a^&b^%PATH^%^"')
    expect(cmdArg('plain')).toBe('^"plain^"')
    for (const arg of nasty) expect(cmdArg(arg)).not.toMatch(/(^|[^^])[&|<>()%!]/)
  })

  test.runIf(process.platform === 'win32')('path_with_ampersand_and_percent_arrives_unchanged', async () => {
    const dir = tempDir()
    const echo = join(dir, 'echo.mjs')
    writeFileSync(echo, 'process.stdout.write(JSON.stringify(process.argv.slice(2)))')
    // The way runIt spawns claude: through the shell, every argument escaped.
    const child = spawn('node', [echo, ...nasty].map((a) => cmdArg(a)), { shell: true, stdio: ['ignore', 'pipe', 'inherit'] })
    let out = ''
    child.stdout.on('data', (chunk) => (out += String(chunk)))
    const code = await new Promise((done) => child.on('close', done))
    expect(code).toBe(0)
    expect(JSON.parse(out)).toEqual(nasty)
  })

  test('for_cmd_escapes_the_command_and_double_escapes_shim_args', () => {
    expect(forCmd('C:\\a b&c\\claude.cmd', ['x&y'], 'win32')).toEqual(['C:\\a^ b^&c\\claude.cmd', ['^^^"x^^^&y^^^"']])
    expect(forCmd('C:\\a\\claude.exe', ['x&y'], 'win32')).toEqual(['C:\\a\\claude.exe', ['^"x^&y^"']])
    expect(forCmd('claude', ['-p'], 'linux')).toEqual(['claude', ['-p']])
  })

  /**
   * A `.cmd` shim in `folder` that hands its args to a node program (the way npm's claude.cmd
   * does) and writes them to out.json; plus a `mark.cmd` in the cwd that would show it ran.
   */
  function shim(folder) {
    const root = tempDir()
    const dir = join(root, folder)
    mkdirSync(dir, { recursive: true })
    const echo = join(root, 'echo.mjs')
    const out = join(root, 'out.json')
    writeFileSync(echo, `import { writeFileSync } from 'node:fs'\nwriteFileSync(${JSON.stringify(out)}, JSON.stringify(process.argv.slice(2)))`)
    writeFileSync(join(dir, 'claude.cmd'), `@node "${echo}" %*\r\n`)
    const ran = join(root, 'ran.txt')
    writeFileSync(join(root, 'mark.cmd'), `@echo ran> "${ran}"\r\n`)
    writeFileSync(join(root, 'calc.cmd'), `@echo ran> "${ran}"\r\n`)
    return { root, file: join(dir, 'claude.cmd'), out, ran }
  }

  async function viaCmd({ root, file }, args) {
    // The way runIt spawns claude: through the shell, command and args from forCmd.
    const child = spawn(...forCmd(file, args), { cwd: root, shell: true, stdio: 'ignore' })
    return new Promise((done) => child.on('close', done))
  }

  for (const folder of ['First Last', 'a&calc', 'x & mark']) {
    test.runIf(process.platform === 'win32')(`command_path_${folder}_reaches_the_real_file`, async () => {
      const s = shim(folder)
      expect(await viaCmd(s, ['-p', '--version'])).toBe(0)
      expect(JSON.parse(readFileSync(s.out, 'utf8'))).toEqual(['-p', '--version'])
      expect(existsSync(s.ran)).toBe(false)
    })
  }

  test.runIf(process.platform === 'win32')('args_survive_a_cmd_shim', async () => {
    const s = shim('npm')
    const args = [...nasty, 'a^b', '50%', 'x & mark', '%PATH%^&mark', 'a b  c', 'a"&mark', 'b" & mark "%PATH%']
    expect(await viaCmd(s, args)).toBe(0)
    expect(JSON.parse(readFileSync(s.out, 'utf8'))).toEqual(args)
    expect(existsSync(s.ran)).toBe(false)
  })
})

/** approve-server.js, spawned the way Claude Code spawns it, spoken to in JSON-RPC lines. */
function mcpServer(env) {
  const child = spawn(process.execPath, [SERVER_PATH], { env: { ...process.env, ALEXIA_APPROVE_PORT: '', ALEXIA_APPROVE_TOKEN: '', ...env }, stdio: ['pipe', 'pipe', 'inherit'] })
  cleanup.push(() => child.kill())
  const waiting = new Map()
  let buffer = ''
  child.stdout.setEncoding('utf8')
  child.stdout.on('data', (chunk) => {
    buffer += chunk
    let at
    while ((at = buffer.indexOf('\n')) !== -1) {
      const msg = JSON.parse(buffer.slice(0, at))
      buffer = buffer.slice(at + 1)
      waiting.get(msg.id)?.(msg)
    }
  })
  let id = 0
  const call = (method, params) =>
    new Promise((done) => {
      const n = ++id
      waiting.set(n, done)
      child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: n, method, params }) + '\n')
    })
  const approve = async (args) => {
    const r = await call('tools/call', { name: 'approve', arguments: args })
    return JSON.parse(r.result.content[0].text)
  }
  /** A raw line whose reply carries `id: null`. */
  const raw = (text) =>
    new Promise((done) => {
      waiting.set(null, done)
      child.stdin.write(text + '\n')
    })
  return { call, approve, raw }
}

describe('approve-server.js', () => {
  test(
    'server_returns_claude_json_shapes',
    async () => {
      const seen = []
      const a = await approvals(async ({ tool, input }) => {
        seen.push({ tool, input })
        return tool === 'Bash' ? { allow: false, message: SAID_NO } : { allow: true }
      })
      const s = mcpServer({ ALEXIA_APPROVE_PORT: String(a.port), ALEXIA_APPROVE_TOKEN: a.token })

      const init = await s.call('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'test', version: '1' } })
      expect(init.result.serverInfo.name).toBe('alexia')
      expect(init.result.capabilities.tools).toBeDefined()
      const list = await s.call('tools/list', {})
      expect(list.result.tools.map((t) => t.name)).toEqual(['approve'])
      expect(list.result.tools[0].inputSchema.required).toEqual(['tool_name', 'input'])

      const input = { file_path: 'a.js', old_string: 'x', new_string: 'y' }
      expect(await s.approve({ tool_name: 'Edit', input, tool_use_id: 'toolu_1' })).toEqual({ behavior: 'allow', updatedInput: input })
      expect(await s.approve({ tool_name: 'Bash', input: { command: 'rm -rf /' } })).toEqual({ behavior: 'deny', message: 'The owner said no.' })
      // Two at once share the one connection and each gets its own answer.
      const [x, y] = await Promise.all([s.approve({ tool_name: 'Read', input: { file_path: 'r' } }), s.approve({ tool_name: 'Bash', input: { command: 'ls' } })])
      expect(x.behavior).toBe('allow')
      expect(y.behavior).toBe('deny')
      expect(seen.map((q) => q.tool)).toEqual(['Edit', 'Bash', 'Read', 'Bash'])

      const unknown = await s.call('tools/call', { name: 'something_else', arguments: {} })
      expect(unknown.error).toBeDefined()

      // A line that is JSON but not a request object gets Invalid Request, not silence.
      for (const text of ['null', '42', '"x"', '[]', 'true']) {
        expect(await s.raw(text)).toEqual({ jsonrpc: '2.0', id: null, error: { code: -32600, message: 'Invalid Request' } })
      }
      // And the server still answers after them.
      expect((await s.call('ping', {})).result).toEqual({})
    },
    SLOW,
  )

  test(
    'server_socket_error_denies',
    async () => {
      // A port nobody is listening on any more.
      const gone = createServer()
      await new Promise((done) => gone.listen({ host: '127.0.0.1', port: 0 }, done))
      const port = gone.address().port
      await new Promise((done) => gone.close(done))
      const s = mcpServer({ ALEXIA_APPROVE_PORT: String(port), ALEXIA_APPROVE_TOKEN: 'abc' })
      expect(await s.approve({ tool_name: 'Bash', input: { command: 'ls' } })).toEqual({ behavior: 'deny', message: "I couldn't ask the owner." })

      // No port or token in env at all.
      const bare = mcpServer({})
      expect(await bare.approve({ tool_name: 'Bash', input: { command: 'ls' } })).toEqual({ behavior: 'deny', message: "I couldn't ask the owner." })

      // A wrong token: the plugin closes the socket, and that is deny too.
      const a = await approvals(async () => ({ allow: true }))
      const wrong = mcpServer({ ALEXIA_APPROVE_PORT: String(a.port), ALEXIA_APPROVE_TOKEN: 'f'.repeat(64) })
      expect(await wrong.approve({ tool_name: 'Bash', input: { command: 'ls' } })).toEqual({ behavior: 'deny', message: "I couldn't ask the owner." })
    },
    SLOW,
  )
})

describe('a job', () => {
  test('config_file_removed_after_job', async () => {
    const cacheDir = tempDir()
    const dir = tempDir()
    let during
    const out = await withApprovals({ askMe: 'edits_and_commands', dir, cacheDir, job: 'job-1', elicit: undefined, node: '/usr/bin/node' }, async (flags) => {
      expect(flags).toEqual(['--mcp-config', join(cacheDir, 'mcp-job-1.json'), '--permission-prompt-tool', PROMPT_TOOL])
      during = JSON.parse(readFileSync(flags[1], 'utf8'))
      // The socket is up while the job runs.
      const c = client(Number(during.mcpServers.alexia.env.ALEXIA_APPROVE_PORT))
      await c.ready
      return 'finished'
    })
    expect(out).toBe('finished')
    expect(during).toEqual({
      mcpServers: {
        alexia: {
          command: '/usr/bin/node',
          args: [SERVER_PATH],
          env: { ALEXIA_APPROVE_PORT: expect.stringMatching(/^\d+$/), ALEXIA_APPROVE_TOKEN: expect.stringMatching(/^[0-9a-f]{64}$/) },
        },
      },
    })
    expect(readdirSync(cacheDir)).toEqual([])
    // And the socket is gone with it.
    const c = client(Number(during.mcpServers.alexia.env.ALEXIA_APPROVE_PORT))
    await c.closed()

    // A job that fails cleans up the same way.
    await expect(
      withApprovals({ askMe: 'commands', dir, cacheDir, job: 'job-2' }, async (flags) => {
        expect(existsSync(flags[1])).toBe(true)
        throw new Error('it broke')
      }),
    ).rejects.toThrow('it broke')
    expect(readdirSync(cacheDir)).toEqual([])

    // A job id cannot walk out of the cache.
    await withApprovals({ askMe: 'commands', dir, cacheDir, job: '../../evil' }, async (flags) => {
      expect(flags[1]).toBe(join(cacheDir, 'mcp-evil.json'))
    })

    // No cache at all: it does not run rather than run unasked.
    let ran = false
    await expect(withApprovals({ askMe: 'commands', dir, cacheDir: '' }, async () => (ran = true))).rejects.toThrow()
    expect(ran).toBe(false)
  })

  test('never_mode_adds_no_flags', async () => {
    const cacheDir = tempDir()
    let given
    await withApprovals({ askMe: 'never', dir: tempDir(), cacheDir, job: 'j' }, async (flags) => {
      given = flags
      expect(readdirSync(cacheDir)).toEqual([])
    })
    expect(given).toEqual([])
  })
})
