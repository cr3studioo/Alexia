// SPDX-License-Identifier: AGPL-3.0-only
import { EventEmitter } from 'node:events'
import { createServer } from 'node:http'
import { join } from 'node:path'
import { afterEach, expect, test } from 'vitest'
import { createStt } from '../stt.js'

const quiet = { info() {}, warn() {}, error() {} }
const paths = { path: (name) => join('models', name) }
const find = async (dir) => join(dir, 'whisper-server')

const cleanup = []
afterEach(async () => {
  for (const close of cleanup.splice(0)) await close()
})

/** A `spawn` whose "whisper-server" is an HTTP server in this process, on the port it was asked for. */
function fakeSpawn(reply = { text: ' hello ', language: 'en' }) {
  const launches = []
  const requests = []
  const spawn = (program, args) => {
    const port = Number(args[args.indexOf('--port') + 1])
    const child = new EventEmitter()
    const http = createServer((request, response) => {
      const chunks = []
      request.on('data', (chunk) => chunks.push(chunk))
      request.on('end', () => {
        if (request.method === 'POST') requests.push({ url: request.url, body: Buffer.concat(chunks) })
        response.writeHead(200, { 'content-type': 'application/json' })
        response.end(JSON.stringify(reply))
      })
    })
    http.listen(port, '127.0.0.1')
    const down = () => new Promise((resolve) => http.close(() => resolve()))
    child.kill = () => {
      http.closeAllConnections()
      void down().then(() => child.emit('exit', null))
    }
    child.crash = () => {
      http.closeAllConnections()
      void down().then(() => child.emit('exit', 1))
    }
    cleanup.push(() => {
      http.closeAllConnections()
      return down().catch(() => {})
    })
    const launch = { program, args, child, kind: program.includes('whisper-cuda') ? 'gpu' : 'cpu' }
    launches.push(launch)
    return child
  }
  return { spawn, launches, requests }
}

const pcm = Int16Array.from({ length: 1600 }, (_, i) => (i % 50) * 100)

test('transcribe_posts_wav_and_reads_language', async () => {
  const fake = fakeSpawn({ text: ' Ahoj světe. ', language: 'czech' })
  const stt = createStt(paths, { log: quiet, spawn: fake.spawn, find })
  cleanup.push(async () => stt.stop())
  const heard = await stt.transcribe(pcm)
  expect(heard).toEqual({ text: 'Ahoj světe.', lang: 'cs' })
  expect(fake.launches).toHaveLength(1)
  const args = fake.launches[0].args
  expect(args).toContain('127.0.0.1')
  expect(args[args.indexOf('-l') + 1]).toBe('auto')
  expect(args[args.indexOf('-m') + 1]).toBe(join('models', 'stt-large-v3-turbo'))
  expect(fake.requests).toHaveLength(1)
  const { url, body } = fake.requests[0]
  expect(url).toBe('/inference')
  expect(body.includes(Buffer.from('RIFF'))).toBe(true)
  expect(body.includes(Buffer.from('WAVEfmt '))).toBe(true)
  expect(body.includes(Buffer.from('verbose_json'))).toBe(true)
})

test('gpu_false_switches_to_cpu', async () => {
  const fake = fakeSpawn()
  const stt = createStt(paths, { log: quiet, spawn: fake.spawn, find, now: () => 1000 })
  cleanup.push(async () => stt.stop())
  await stt.start()
  expect(stt.running()).toBe('gpu')
  expect(fake.launches.map((l) => l.kind)).toEqual(['gpu'])

  stt.gpu(false)
  expect(stt.running()).toBeUndefined()
  await stt.transcribe(pcm)
  expect(stt.running()).toBe('cpu')
  const cpu = fake.launches[1]
  expect(cpu.kind).toBe('cpu')
  expect(cpu.args[cpu.args.indexOf('-m') + 1]).toBe(join('models', 'stt-base'))

  // Back on the GPU at once, not after a minute; the CPU one is then stopped.
  stt.gpu(true)
  await stt.transcribe(pcm)
  expect(stt.running()).toBe('gpu')
  expect(fake.launches.map((l) => l.kind)).toEqual(['gpu', 'cpu', 'gpu'])
})

test('crash_restarts_at_most_once_a_minute', async () => {
  const fake = fakeSpawn()
  let clock = 1_000_000
  const stt = createStt(paths, { log: quiet, spawn: fake.spawn, find, now: () => clock })
  cleanup.push(async () => stt.stop())
  await stt.start()
  const gpus = () => fake.launches.filter((l) => l.kind === 'gpu').length
  expect(gpus()).toBe(1)

  fake.launches[0].child.crash()
  await new Promise((resolve) => setTimeout(resolve, 200))
  expect(stt.running()).toBeUndefined()

  // Within the minute: CPU answers, the GPU one is not started again.
  clock += 30_000
  expect((await stt.transcribe(pcm)).text).toBe('hello')
  expect(stt.running()).toBe('cpu')
  expect(gpus()).toBe(1)
  await stt.transcribe(pcm)
  expect(gpus()).toBe(1)

  // After it: one more try.
  clock += 31_000
  await stt.transcribe(pcm)
  expect(gpus()).toBe(2)
  expect(stt.running()).toBe('gpu')
})
