// SPDX-License-Identifier: AGPL-3.0-only
import { createHash } from 'node:crypto'
import { existsSync } from 'node:fs'
import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, expect, test } from 'vitest'
import { createFetcher, MODELS } from '../fetch.js'

const BODY = Buffer.from('not really a model, but it has a length and a hash. '.repeat(2000))
const sha = (bytes) => createHash('sha256').update(bytes).digest('hex')

let http
let dir
let base

beforeEach(async () => {
  dir = await mkdtemp(join(tmpdir(), 'live-voice-fetch-'))
  http = createServer((request, response) => {
    response.writeHead(200, { 'content-length': BODY.length })
    // In two writes, so progress has more than one step to report.
    response.write(BODY.subarray(0, BODY.length >> 1))
    setTimeout(() => response.end(BODY.subarray(BODY.length >> 1)), 20)
  })
  await new Promise((resolve) => http.listen(0, '127.0.0.1', resolve))
  base = `http://127.0.0.1:${http.address().port}`
})

afterEach(async () => {
  await new Promise((resolve) => http.close(resolve))
  await rm(dir, { recursive: true, force: true })
})

const table = (over = {}) => ({ fake: { url: `${base}/fake.bin`, sha256: sha(BODY), size: BODY.length, unpack: 'file', ...over } })

test('sha_mismatch_rejected', async () => {
  const fetcher = createFetcher(dir, table({ sha256: sha('something else') }))
  await expect(fetcher.fetch(['fake'])).rejects.toThrow(/checksum/)
  expect(fetcher.ready(['fake'])).toBe(false)
  expect(existsSync(join(dir, 'fake'))).toBe(false)
})

test('progress_reported', async () => {
  const fetcher = createFetcher(dir, table())
  const seen = []
  await fetcher.fetch(['fake'], (done, total, message) => seen.push([done, total, message]))
  expect(seen.length).toBeGreaterThan(1)
  expect(seen.every(([, total]) => total === BODY.length)).toBe(true)
  const dones = seen.map(([done]) => done)
  expect(dones).toEqual([...dones].sort((a, b) => a - b))
  expect(dones.at(-1)).toBe(BODY.length)
})

test('ready_after_fetch', async () => {
  const fetcher = createFetcher(dir, table())
  expect(fetcher.ready(['fake'])).toBe(false)
  await fetcher.fetch(['fake'])
  expect(fetcher.ready(['fake'])).toBe(true)
  expect(await readFile(fetcher.path('fake'))).toEqual(BODY)
  // A second fetch has nothing left to do.
  const seen = []
  await fetcher.fetch(['fake'], (...step) => seen.push(step))
  expect(seen).toEqual([])
})

test('every_model_pinned_with_sha256', () => {
  const names = Object.keys(MODELS)
  for (const wanted of ['whisper-cuda', 'whisper-cpu', 'stt-large-v3-turbo', 'stt-base', 'silero-vad', 'kws-gigaspeech', 'speaker-embedding', 'kokoro-multi-lang', 'piper-cs-jirka']) {
    expect(names, wanted).toContain(wanted)
  }
  for (const [name, one] of Object.entries(MODELS)) {
    expect(one.sha256, name).toMatch(/^[0-9a-f]{64}$/)
    expect(one.size, name).toBeGreaterThan(0)
    expect(one.url, name).toMatch(/^https:\/\//)
    expect(['zip', 'tar', 'file'], name).toContain(one.unpack)
  }
})
