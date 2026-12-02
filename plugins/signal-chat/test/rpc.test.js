// SPDX-License-Identifier: AGPL-3.0-only
import { EventEmitter } from 'node:events'
import { PassThrough } from 'node:stream'
import { expect, test } from 'vitest'
import { createRpc } from '../rpc.js'

const ME = '+10000000001'

/** A child process that only says what the test writes, and a timer the test fires itself. */
function fake() {
  const children = []
  const delays = []
  const timers = []
  const spawn = () => {
    const child = new EventEmitter()
    child.stdin = new PassThrough()
    child.stdout = new PassThrough()
    child.stderr = new PassThrough()
    child.kill = () => child.emit('close')
    children.push(child)
    return child
  }
  const later = (run, ms) => {
    delays.push(ms)
    timers.push(run)
  }
  const rpc = createRpc({ command: 'java', account: ME, read: async (envelope) => envelope.item, spawn, later, now: () => 0 })
  rpc.start()
  return { rpc, children, delays, timers }
}

test('receive_notifications_queued', async () => {
  const { rpc, children } = fake()
  const waiting = rpc.queue.take(20_000)
  const line = (item) => `${JSON.stringify({ jsonrpc: '2.0', method: 'receive', params: { envelope: { item } } })}\n`
  children[0].stdout.write(`not json\n${line(null)}${line({ id: '1' })}`)
  expect(await waiting).toEqual([{ id: '1' }])
  await rpc.stop()
})

test('send_builds_self_recipient_only', async () => {
  const { rpc, children } = fake()
  const written = new Promise((resolve) => children[0].stdin.once('data', (chunk) => resolve(JSON.parse(String(chunk)))))
  const sent = rpc.send({ message: 'hi', recipient: ['+10000000002'] })
  const request = await written
  expect(request.method).toBe('send')
  expect(request.params).toEqual({ recipient: [ME], message: 'hi' })
  children[0].stdout.write(`${JSON.stringify({ jsonrpc: '2.0', id: request.id, result: { timestamp: 9 } })}\n`)
  expect(await sent).toEqual({ timestamp: 9 })
  await rpc.stop()
})

test('child_exit_restarts_with_backoff', async () => {
  const { rpc, children, delays, timers } = fake()
  const lost = rpc.send({ message: 'hi' })
  children[0].emit('close')
  await expect(lost).rejects.toThrow(/not connected/)
  timers[0]()
  children[1].emit('close')
  timers[1]()
  expect(children.length).toBe(3)
  expect(delays).toEqual([1000, 2000])
  await rpc.stop()
  // a stopped one does not come back
  expect(delays.length).toBe(2)
})
