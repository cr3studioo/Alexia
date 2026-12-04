// SPDX-License-Identifier: AGPL-3.0-only
import { createServer } from 'node:http'
import { afterEach, expect, test } from 'vitest'
import { post, send } from '../index.js'

const servers = []
afterEach(() => {
  for (const server of servers.splice(0)) {
    server.closeAllConnections()
    server.close()
  }
})

/** A local server and the settings line that lists it as `home`. */
async function listen(handle) {
  const server = createServer(handle)
  servers.push(server)
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  return { hooks: `home = http://127.0.0.1:${server.address().port}/hook` }
}

test('posts_json_to_listed_url', async () => {
  const seen = []
  const settings = await listen((request, response) => {
    let body = ''
    request.on('data', (chunk) => (body += chunk))
    request.on('end', () => {
      seen.push({ method: request.method, url: request.url, type: request.headers['content-type'], body })
      response.writeHead(201).end('made')
    })
  })
  const result = await send(settings, { name: 'home', payload: { on: true, who: 'Václav' } })
  expect(seen).toEqual([{ method: 'POST', url: '/hook', type: 'application/json', body: '{"on":true,"who":"Václav"}' }])
  expect(result.structuredContent).toEqual({ status: 201, reply: 'made', untrusted: true })
  const refused = await send(settings, { name: 'elsewhere' })
  expect(refused.isError).toBe(true)
  expect(seen).toHaveLength(1)
})

test('reply_capped_and_untrusted', async () => {
  const settings = await listen((_request, response) => response.end('x'.repeat(100_000)))
  const result = await send(settings, { name: 'home' })
  expect(result.structuredContent.reply).toBe('x'.repeat(2048))
  expect(result.content[0].text).toContain('untrusted text')
})

test('timeout_says_so', async () => {
  const settings = await listen(() => {})
  const result = await send(settings, { name: 'home' }, 300)
  expect(result.isError).toBe(true)
  expect(result.content[0].text).toContain('did not answer within 0.3 seconds')
})

test('a name that resolves to a private address is refused', async () => {
  await expect(post('https://localhost:1/hook', '{}')).rejects.toThrow(/private address/)
})
