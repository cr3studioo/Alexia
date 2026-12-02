// SPDX-License-Identifier: AGPL-3.0-only
import { realpathSync } from 'node:fs'
import { lookup } from 'node:dns/promises'
import { isIP } from 'node:net'
import { pathToFileURL } from 'node:url'
import { fromJsonSchema, log, plugin } from '@alexia/sdk'
import { compare } from './compare.js'
import { findPrices } from './prices.js'

/** Shopping: reads public pages only. It never logs in and never buys. */

const TIMEOUT_MS = 10_000
const MAX_BODY = 2_000_000
const MAX_REDIRECTS = 5
// An ordinary browser's string, naming no person.
const USER_AGENT = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36'

// The private-address rule below is copied from page-watch: plugins share no code.

/** An IPv6 address as eight 16-bit groups, or undefined if it is not one. */
function ipv6Groups(text) {
  let s = text.replace(/^\[|\]$/g, '').split('%')[0]
  const tail = /(\d+\.\d+\.\d+\.\d+)$/.exec(s)
  if (tail) {
    const p = tail[1].split('.').map(Number)
    if (p.some((n) => n > 255)) return undefined
    s = `${s.slice(0, -tail[1].length)}${((p[0] << 8) | p[1]).toString(16)}:${((p[2] << 8) | p[3]).toString(16)}`
  }
  const halves = s.split('::')
  if (halves.length > 2) return undefined
  const head = halves[0] ? halves[0].split(':') : []
  const rest = halves.length === 2 && halves[1] ? halves[1].split(':') : []
  const missing = 8 - head.length - rest.length
  if (halves.length === 1 ? missing !== 0 : missing < 1) return undefined
  const all = [...head, ...Array(halves.length === 2 ? missing : 0).fill('0'), ...rest]
  const groups = all.map((g) => (/^[0-9a-f]{1,4}$/i.test(g) ? parseInt(g, 16) : Number.NaN))
  return groups.length === 8 && groups.every((g) => !Number.isNaN(g)) ? groups : undefined
}

function publicV4(a, b, c) {
  if (a === 0 || a === 10 || a === 127 || a >= 224) return false
  if (a === 100 && b >= 64 && b <= 127) return false
  if (a === 169 && b === 254) return false
  if (a === 172 && b >= 16 && b <= 31) return false
  if (a === 192 && b === 168) return false
  if (a === 192 && b === 0 && (c === 0 || c === 2)) return false
  if (a === 198 && (b === 18 || b === 19)) return false
  if (a === 198 && b === 51 && c === 100) return false
  if (a === 203 && b === 0 && c === 113) return false
  return true
}

/** Is this an address on the public internet? Loopback, private, link-local and reserved ranges are not. */
function isPublicAddress(address) {
  const text = String(address).trim().replace(/^\[|\]$/g, '')
  if (isIP(text) === 4) {
    const [a, b, c] = text.split('.').map(Number)
    return publicV4(a, b, c)
  }
  const g = ipv6Groups(text)
  if (!g) return false
  const embedded = (hi, lo) => publicV4(hi >> 8, hi & 255, lo >> 8)
  if (g.slice(0, 7).every((x) => x === 0) && g[7] <= 1) return false // :: and ::1
  // ::ffff:a.b.c.d (mapped), ::a.b.c.d (compatible) and 64:ff9b::a.b.c.d (NAT64) carry an IPv4 address.
  if (g.slice(0, 5).every((x) => x === 0) && (g[5] === 0xffff || g[5] === 0)) return embedded(g[6], g[7])
  if (g[0] === 0x64 && g[1] === 0xff9b && g.slice(2, 6).every((x) => x === 0)) return embedded(g[6], g[7])
  if (g[0] === 0x2002) return embedded(g[1], g[2]) // 6to4
  if (g.slice(0, 4).every((x) => x === 0) && g[4] === 0xffff && g[5] === 0) return false // ::ffff:0:0:0/96 IPv4-translated
  if (g[0] === 0x64 && g[1] === 0xff9b && g[2] === 1) return false // 64:ff9b:1::/48 local-use NAT64
  if (g[0] === 0x100 && g.slice(1, 4).every((x) => x === 0)) return false // 100::/64 discard
  if (g[0] === 0x2001 && g[1] === 0) return false // 2001::/32 Teredo
  if ((g[0] & 0xfe00) === 0xfc00) return false // fc00::/7
  if ((g[0] & 0xffc0) === 0xfe80) return false // fe80::/10
  if ((g[0] & 0xffc0) === 0xfec0) return false // fec0::/10 site-local
  if ((g[0] & 0xff00) === 0xff00) return false // multicast
  if (g[0] === 0x2001 && g[1] === 0x0db8) return false // documentation
  return true
}

/** One page, redirects followed by hand so that every hop's address is checked. */
export async function getPage(raw, deps = {}) {
  const doFetch = deps.fetch ?? ((...a) => globalThis.fetch(...a))
  const resolve = deps.resolve ?? (async (host) => (await lookup(host, { all: true })).map((a) => a.address))
  const signal = AbortSignal.timeout(TIMEOUT_MS)
  let url = new URL(raw)
  for (let hop = 0; hop <= MAX_REDIRECTS; hop++) {
    if (url.protocol !== 'http:' && url.protocol !== 'https:') throw new Error('Only http and https addresses are read.')
    const bare = url.hostname.replace(/^\[|\]$/g, '')
    const found = isIP(bare) ? [bare] : await resolve(bare)
    if (!found.length || !found.every(isPublicAddress)) throw new Error(`${url.host} is not a public website.`)
    const res = await doFetch(url.href, {
      headers: { 'user-agent': USER_AGENT, accept: 'text/html,application/xhtml+xml,*/*;q=0.5' },
      redirect: 'manual',
      signal,
    })
    const where = res.status >= 300 && res.status < 400 ? res.headers.get('location') : undefined
    if (where) {
      url = new URL(where, url)
      continue
    }
    if (res.status < 200 || res.status >= 300) throw new Error(`${url.host} answered ${res.status}.`)
    const chunks = []
    let size = 0
    for await (const chunk of res.body ?? []) {
      chunks.push(chunk)
      size += chunk.length
      if (size >= MAX_BODY) break
    }
    const bytes = globalThis.Buffer.concat(chunks).subarray(0, MAX_BODY)
    return { url: url.href, text: new globalThis.TextDecoder().decode(bytes) }
  }
  throw new Error(`${url.host} kept redirecting.`)
}

const alexia = plugin()
const RO = { readOnlyHint: true, destructiveHint: false, openWorldHint: true }
const strings = { type: 'array', maxItems: 5, items: { type: 'string', maxLength: 200 } }
const capability = (cap, args) => alexia.capability(cap, args)

alexia.tool(
  'prices',
  {
    description: 'Where a product is sold and for how much, from price comparators and shop pages, cheapest first with shipping where known. Read-only: it never buys.',
    inputSchema: fromJsonSchema({
      type: 'object',
      properties: {
        product: { type: 'string', minLength: 2, maxLength: 300, description: 'The product name and model.' },
        limit: { type: 'integer', minimum: 1, maximum: 15 },
      },
      required: ['product'],
    }),
    annotations: RO,
  },
  (args) => findPrices({ capability, getPage, settings: () => alexia.settings(), storage: alexia.storage }, args),
)

alexia.tool(
  'compare',
  {
    description: 'Buying research: reads reviews and returns a short table of candidates for a need, with pros, cons and sources.',
    inputSchema: fromJsonSchema({
      type: 'object',
      properties: {
        need: { type: 'string', minLength: 3, maxLength: 500 },
        budget: { type: 'string', maxLength: 100, description: 'With currency, such as "8000 CZK".' },
        must: strings,
        candidates: strings,
      },
      required: ['need'],
    }),
    annotations: RO,
  },
  (args, ctx) => {
    const sample = async (systemPrompt, words) => {
      const response = await alexia.server.server.createMessage(
        { systemPrompt, messages: [{ role: 'user', content: { type: 'text', text: words } }], maxTokens: 2500 },
        { signal: ctx.mcpReq.signal, timeout: 100_000 },
      )
      return response.content?.type === 'text' ? response.content.text : ''
    }
    return compare({ capability, sample }, args)
  },
)

alexia.tool(
  'cache_clear',
  {
    description: 'Forget the price look-ups kept for the last 24 hours, so the next one reads the pages again.',
    annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: true, openWorldHint: false },
  },
  async () => {
    await alexia.storage.delete('lookups', { all: true })
    return { content: [{ type: 'text', text: 'Price cache cleared.' }] }
  },
)

if (isEntry()) {
  await alexia.start()
  log.info(`${alexia.manifest.name} is ready`)
}

/** True when run as the entry point. argv[1] is resolved through links (a junction or symlink
 * to the plugins folder), because Node already resolves import.meta.url. */
function isEntry() {
  if (!process.argv[1]) return false
  try {
    return import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href
  } catch {
    return false
  }
}

export default alexia
