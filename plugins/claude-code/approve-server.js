// SPDX-License-Identifier: AGPL-3.0-only
import { connect } from 'node:net'
import { createInterface } from 'node:readline'

/**
 * The MCP stdio server Claude Code starts for `--permission-prompt-tool mcp__alexia__approve`
 * (P7-22). Named `alexia`, one tool, `approve`.
 *
 * Raw JSON-RPC lines rather than `@alexia/sdk`: Claude Code starts this file with `node` from
 * the job's folder, outside the plugin host, and the SDK's server is the plugin side of
 * Alexia's own protocol. Nothing here needs a dependency, so it has none.
 *
 * It asks the plugin over `127.0.0.1:${ALEXIA_APPROVE_PORT}` with `ALEXIA_APPROVE_TOKEN`, both
 * from env and never argv, and returns the JSON Claude Code expects as its text:
 * `{"behavior":"allow","updatedInput":<input>}` or `{"behavior":"deny","message":"…"}`.
 * **Any error is deny.**
 */

const CANNOT_ASK = "I couldn't ask the owner."
const SAID_NO = 'The owner said no.'
const MAX_LINE = 256 * 1024
/** Longer than the owner is ever given; past it, nobody is coming. */
const WAIT_MS = 10 * 60_000

const port = Number(process.env.ALEXIA_APPROVE_PORT)
const token = process.env.ALEXIA_APPROVE_TOKEN ?? ''

const deny = (message) => ({ behavior: 'deny', message })

/** One connection for the life of this process, shared by every question; ids pair answers. */
let link
let nextId = 1

function connection() {
  if (link !== undefined) return link
  const pending = new Map()
  const fail = () => {
    for (const settle of pending.values()) settle(undefined)
    pending.clear()
    if (link === made) link = undefined
  }
  const made = new Promise((ready) => {
    if (!Number.isInteger(port) || port <= 0 || port > 65535 || token === '') {
      ready(undefined)
      return
    }
    const socket = connect({ host: '127.0.0.1', port })
    socket.setEncoding('utf8')
    let buffer = ''
    socket.on('connect', () => {
      socket.write(JSON.stringify({ token }) + '\n')
      ready({ socket, pending })
    })
    socket.on('data', (chunk) => {
      buffer += chunk
      let at
      while ((at = buffer.indexOf('\n')) !== -1) {
        const text = buffer.slice(0, at)
        buffer = buffer.slice(at + 1)
        let reply
        try {
          reply = JSON.parse(text)
        } catch {
          continue
        }
        const settle = pending.get(reply?.id)
        if (settle) {
          pending.delete(reply.id)
          settle(reply)
        }
      }
      if (buffer.length > MAX_LINE) socket.destroy()
    })
    socket.on('error', () => {
      ready(undefined)
      fail()
    })
    socket.on('close', () => {
      ready(undefined)
      fail()
    })
  })
  link = made
  return made
}

/** Ask the plugin; the answer as Claude Code wants it. Never throws. */
async function approve(args) {
  const tool = typeof args?.tool_name === 'string' ? args.tool_name : ''
  const input = args?.input !== null && typeof args?.input === 'object' ? args.input : {}
  try {
    const open = await connection()
    if (open === undefined) return deny(CANNOT_ASK)
    const id = nextId++
    const reply = await new Promise((settle) => {
      const timer = setTimeout(() => {
        open.pending.delete(id)
        settle(undefined)
      }, WAIT_MS)
      open.pending.set(id, (r) => {
        clearTimeout(timer)
        settle(r)
      })
      const line = JSON.stringify({ id, tool, input }) + '\n'
      if (Buffer.byteLength(line) > MAX_LINE) {
        open.pending.delete(id)
        clearTimeout(timer)
        settle(undefined)
        return
      }
      open.socket.write(line)
    })
    if (reply === undefined) return deny(CANNOT_ASK)
    if (reply.allow === true) return { behavior: 'allow', updatedInput: input }
    return deny(typeof reply.message === 'string' && reply.message !== '' ? reply.message : SAID_NO)
  } catch {
    return deny(CANNOT_ASK)
  }
}

const TOOL = {
  name: 'approve',
  description: "Asks Alexia's owner whether Claude Code may use a tool. Answers allow or deny.",
  inputSchema: {
    type: 'object',
    properties: {
      tool_name: { type: 'string', description: 'The tool Claude Code wants to use.' },
      input: { type: 'object', description: 'What it would be called with.' },
      tool_use_id: { type: 'string' },
    },
    required: ['tool_name', 'input'],
  },
}

const send = (message) => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...message }) + '\n')

async function handle(message) {
  const { id, method, params } = message
  if (id === undefined || id === null) return // a notification: nothing to answer
  switch (method) {
    case 'initialize':
      return send({
        id,
        result: {
          protocolVersion: typeof params?.protocolVersion === 'string' ? params.protocolVersion : '2025-06-18',
          capabilities: { tools: {} },
          serverInfo: { name: 'alexia', version: '0.1.0' },
        },
      })
    case 'ping':
      return send({ id, result: {} })
    case 'tools/list':
      return send({ id, result: { tools: [TOOL] } })
    case 'tools/call': {
      if (params?.name !== 'approve') return send({ id, error: { code: -32602, message: `No tool called ${String(params?.name)}.` } })
      const answer = await approve(params.arguments ?? {})
      return send({ id, result: { content: [{ type: 'text', text: JSON.stringify(answer) }] } })
    }
    default:
      return send({ id, error: { code: -32601, message: `Method not found: ${String(method)}` } })
  }
}

const lines = createInterface({ input: process.stdin, crlfDelay: Infinity })
lines.on('line', (text) => {
  if (text.trim() === '') return
  let message
  try {
    message = JSON.parse(text)
  } catch {
    send({ id: null, error: { code: -32700, message: 'Parse error' } })
    return
  }
  if (message === null || typeof message !== 'object' || Array.isArray(message)) {
    send({ id: null, error: { code: -32600, message: 'Invalid Request' } })
    return
  }
  void handle(message).catch(() => {})
})
lines.on('close', () => process.exit(0))
