// SPDX-License-Identifier: AGPL-3.0-only
import { connect } from 'node:net'
import { networkInterfaces } from 'node:os'
import { afterEach, expect, test } from 'vitest'
import { sessionResult, startServer } from '../server.js'
import { base64FromPcm } from '../wav.js'

const WAIT = 20_000
const open = []
const quiet = { info() {}, warn() {}, error() {} }

afterEach(async () => {
  for (const close of open.splice(0)) await close()
})

async function until(check, what) {
  const end = Date.now() + WAIT
  while (Date.now() < end) {
    if (check()) return
    await new Promise((resolve) => setTimeout(resolve, 10))
  }
  throw new Error(`timed out waiting for ${what}`)
}

/** Fake modules that write down what they were asked. */
function fakes() {
  const calls = []
  const note = (name) => (...args) => void calls.push([name, ...args])
  return {
    calls,
    hear: { open: note('open'), audio: note('audio'), close: note('close'), playing: note('playing'), follow: note('follow'), gpu: note('gpu'), langs: () => ['en', 'cs'], stop() {} },
    speak: { say: note('say'), hush: note('hush'), stop() {} },
    speaker: { enrolled: () => true },
  }
}

async function serve() {
  const modules = fakes()
  const server = await startServer({ ...modules, log: quiet })
  open.push(() => server.close())
  return { server, ...modules }
}

/** A client that collects the lines it is sent and notes when it is closed. */
async function client(port) {
  const socket = connect(port, '127.0.0.1')
  const lines = []
  let buffer = ''
  let closed = false
  socket.on('data', (data) => {
    buffer += data.toString('utf8')
    const parts = buffer.split('\n')
    buffer = parts.pop()
    for (const part of parts) lines.push(JSON.parse(part))
  })
  socket.on('error', () => {})
  socket.on('close', () => (closed = true))
  await new Promise((resolve) => socket.once('connect', resolve))
  open.push(() => socket.destroy())
  return {
    lines,
    socket,
    isClosed: () => closed,
    send: (object) => socket.write(`${JSON.stringify(object)}\n`),
  }
}

const hello = (token) => ({ t: 'hello', token, appVersion: '0.0.0' })

test('hello_with_token_gets_ready', async () => {
  const { server } = await serve()
  const token = server.token()
  const hub = await client(server.port)
  hub.send(hello(token))
  await until(() => hub.lines.length > 0, 'ready')
  expect(hub.lines[0]).toEqual({ t: 'ready', wake: 'hey alexia', langs: ['en', 'cs'], enrolled: true })
})

test('wrong_token_closes', async () => {
  const { server } = await serve()
  server.token()
  const hub = await client(server.port)
  hub.send(hello('0'.repeat(32)))
  await until(() => hub.isClosed(), 'the socket to close')
  expect(hub.lines).toEqual([])
})

test('first_line_not_hello_closes', async () => {
  const { server, calls } = await serve()
  server.token()
  const hub = await client(server.port)
  hub.send({ t: 'open', src: 'hub', mode: 'converse' })
  await until(() => hub.isClosed(), 'the socket to close')
  expect(calls).toEqual([])
})

test('new_token_closes_old_connection', async () => {
  const { server } = await serve()
  const first = server.token()
  const hub = await client(server.port)
  hub.send(hello(first))
  await until(() => hub.lines.length > 0, 'ready')
  const second = server.token()
  expect(second).not.toBe(first)
  expect(second).toMatch(/^[0-9a-f]{32}$/)
  await until(() => hub.isClosed(), 'the old connection to close')
  const again = await client(server.port)
  again.send(hello(first))
  await until(() => again.isClosed(), 'the old token to be refused')
})

test('lines_dispatch_to_modules', async () => {
  const { server, calls } = await serve()
  const hub = await client(server.port)
  hub.send(hello(server.token()))
  await until(() => hub.lines.length > 0, 'ready')
  const pcm = Int16Array.from([1, -2, 300, -32768, 32767])
  hub.send({ t: 'open', src: 'hub', mode: 'captions' })
  hub.send({ t: 'audio', src: 'hub', pcm: base64FromPcm(pcm) })
  hub.send({ t: 'playing', src: 'hub', on: true })
  hub.send({ t: 'follow', src: 'hub', ms: 8000 })
  hub.send({ t: 'say', id: 'a-1', text: 'Hello', lang: 'en' })
  hub.send({ t: 'hush', id: 'a-1' })
  hub.send({ t: 'gpu', allowed: false })
  hub.send({ t: 'nonsense', whatever: 1 })
  hub.send({ t: 'close', src: 'hub' })
  await until(() => calls.length >= 8, 'the eight known lines')
  expect(calls.map((call) => call[0])).toEqual(['open', 'audio', 'playing', 'follow', 'say', 'hush', 'gpu', 'close'])
  expect(calls[0]).toEqual(['open', 'hub', 'captions'])
  expect(Array.from(calls[1][2])).toEqual(Array.from(pcm))
  expect(calls[2]).toEqual(['playing', 'hub', true])
  expect(calls[3]).toEqual(['follow', 'hub', 8000])
  expect(calls[4][1]).toMatchObject({ id: 'a-1', text: 'Hello', lang: 'en' })
  expect(calls[5]).toEqual(['hush', 'a-1'])
  expect(calls[6]).toEqual(['gpu', false])
})

test('oversized_line_dropped', async () => {
  const { server, calls } = await serve()
  const hub = await client(server.port)
  hub.send(hello(server.token()))
  await until(() => hub.lines.length > 0, 'ready')
  hub.socket.write(`${'x'.repeat(1024 * 1024 + 10)}\n`)
  hub.send({ t: 'close', src: 'hub' })
  await until(() => calls.length >= 1, 'the line after the long one')
  expect(calls).toEqual([['close', 'hub']])
  expect(hub.isClosed()).toBe(false)
})

test('binds_127_0_0_1_only', async () => {
  const { server } = await serve()
  const hub = await client(server.port)
  expect(hub.socket.remoteAddress).toBe('127.0.0.1')
  // Every other address of this machine must refuse: IPv6 loopback, and any LAN address.
  const others = ['::1', ...Object.values(networkInterfaces()).flat().filter((one) => one && one.family === 'IPv4' && !one.internal).map((one) => one.address)]
  for (const host of others) {
    const refused = await new Promise((resolve) => {
      const socket = connect({ port: server.port, host, timeout: 5000 })
      socket.once('connect', () => (socket.destroy(), resolve(false)))
      socket.once('timeout', () => (socket.destroy(), resolve(true)))
      socket.once('error', () => resolve(true))
    })
    expect(refused, host).toBe(true)
  }
})

test('session_tool_returns_port_and_token_json', async () => {
  const { server } = await serve()
  const result = sessionResult({ port: server.port, token: server.token() })
  const body = JSON.parse(result.content[0].text)
  expect(body.port).toBe(server.port)
  expect(body.port).toBeGreaterThan(0)
  expect(body.token).toMatch(/^[0-9a-f]{32}$/)
  expect(result.structuredContent).toEqual(body)
})
