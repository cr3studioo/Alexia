// SPDX-License-Identifier: AGPL-3.0-only
import { createHash } from 'node:crypto'
import { existsSync } from 'node:fs'
import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, expect, test } from 'vitest'
import { BUILDS, createFetcher } from '../fetch.js'

const BODY = Buffer.from('not really ffmpeg, but it has a length and a hash. '.repeat(2000))
const sha = (bytes) => createHash('sha256').update(bytes).digest('hex')

let http
let dir
let base

beforeEach(async () => {
  dir = await mkdtemp(join(tmpdir(), 'av-fetch-'))
  http = createServer((_request, response) => {
    response.writeHead(200, { 'content-length': BODY.length })
    response.end(BODY)
  })
  await new Promise((resolve) => http.listen(0, '127.0.0.1', resolve))
  base = `http://127.0.0.1:${http.address().port}`
})

afterEach(async () => {
  http.closeAllConnections()
  await new Promise((resolve) => http.close(resolve))
  await rm(dir, { recursive: true, force: true })
})

const fetcher = (over = {}) =>
  createFetcher(dir, { fake: { url: `${base}/ffmpeg.bin`, sha256: sha(BODY), size: BODY.length, unpack: 'file', ...over } }, 'fake')

test('sha_mismatch_rejected', async () => {
  const f = fetcher({ sha256: sha('something else') })
  await expect(f.fetch()).rejects.toThrow(/checksum/)
  expect(f.ready()).toBe(false)
  expect(existsSync(join(dir, 'ffmpeg'))).toBe(false)
})

test('ready_after_fetch', async () => {
  const f = fetcher()
  expect(f.ready()).toBe(false)
  await f.fetch()
  expect(f.ready()).toBe(true)
  expect(await readFile(f.program())).toEqual(BODY)
})

test('every_platform_pinned', () => {
  expect(Object.keys(BUILDS).sort()).toEqual(['darwin-arm64', 'win32-x64'])
  for (const [name, one] of Object.entries(BUILDS)) {
    expect(one.sha256, name).toMatch(/^[0-9a-f]{64}$/)
    expect(one.size, name).toBeGreaterThan(1_000_000)
    expect(one.url, name).toMatch(/^https:\/\//)
    expect(one.url, name).not.toMatch(/latest/)
  }
})
