// SPDX-License-Identifier: AGPL-3.0-only
import { createHash } from 'node:crypto'
import { existsSync } from 'node:fs'
import { mkdtemp, rm } from 'node:fs/promises'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, expect, test } from 'vitest'
import { createFetcher, DOWNLOADS, needed } from '../fetch.js'

const BODY = Buffer.from('not really signal-cli, but it has a length and a hash. '.repeat(2000))
const sha = (bytes) => createHash('sha256').update(bytes).digest('hex')

let http
let dir
let url

beforeEach(async () => {
  dir = await mkdtemp(join(tmpdir(), 'signal-chat-fetch-'))
  http = createServer((_request, response) => response.end(BODY))
  await new Promise((resolve) => http.listen(0, '127.0.0.1', resolve))
  url = `http://127.0.0.1:${http.address().port}/fake.bin`
})

afterEach(async () => {
  await new Promise((resolve) => http.close(resolve))
  await rm(dir, { recursive: true, force: true })
})

const table = (sha256) => ({ fake: { url, sha256, size: BODY.length, unpack: 'file' } })

test('sha_mismatch_rejected', async () => {
  const wrong = createFetcher(dir, table(sha('something else')))
  await expect(wrong.fetch(['fake'])).rejects.toThrow(/checksum/)
  expect(wrong.ready(['fake'])).toBe(false)
  expect(existsSync(join(dir, 'fake'))).toBe(false)
  // the same bytes with the right pin are installed, and an install for another pin is not ready
  const right = createFetcher(dir, table(sha(BODY)))
  await right.fetch(['fake'])
  expect(right.ready(['fake'])).toBe(true)
  expect(wrong.ready(['fake'])).toBe(false)
})

test('every_download_pinned', () => {
  for (const [platform, arch] of [['win32', 'x64'], ['darwin', 'arm64']]) {
    for (const name of needed(platform, arch)) expect(DOWNLOADS[name], name).toBeDefined()
  }
  expect(() => needed('linux', 'x64')).toThrow()
  for (const [name, one] of Object.entries(DOWNLOADS)) {
    expect(one.sha256, name).toMatch(/^[0-9a-f]{64}$/)
    expect(one.size, name).toBeGreaterThan(0)
    expect(one.url, name).toMatch(/^https:\/\/github\.com\//)
  }
})
