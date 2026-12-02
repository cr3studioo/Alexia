// SPDX-License-Identifier: AGPL-3.0-only
import { lookup } from 'node:dns/promises'
import { BlockList, isIP } from 'node:net'
import { fold, parseLine, scale } from './units.js'

/**
 * Recipes: read from a page's `schema.org/Recipe` data or from plain text, scaled to the number
 * of people. A recipe is `{ name, servings, ingredients: [{ item, qty, unit }], steps_md,
 * source_url, tags }`.
 */

const ENTITIES = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: ' ', frac12: '½', frac14: '¼', frac34: '¾' }

const clean = (s) =>
  String(s ?? '')
    .replace(/<[^>]*>/g, ' ')
    .replace(/&(#x?[0-9a-f]+|[a-z0-9]+);/gi, (all, e) => {
      if (e[0] !== '#') return ENTITIES[e.toLowerCase()] ?? all
      const code = e[1] === 'x' || e[1] === 'X' ? parseInt(e.slice(2), 16) : Number(e.slice(1))
      return code <= 0x10ffff ? String.fromCodePoint(code) : all
    })
    .replace(/\s+/g, ' ')
    .trim()

const list = (v) => (Array.isArray(v) ? v : v === undefined || v === null ? [] : [v])

function findRecipe(node) {
  if (!node || typeof node !== 'object') return undefined
  if (!Array.isArray(node) && list(node['@type']).includes('Recipe')) return node
  for (const child of Object.values(node)) {
    const found = findRecipe(child)
    if (found) return found
  }
  return undefined
}

/** HowToStep, HowToSection or bare strings, flattened to one line a step. */
function stepsOf(v) {
  return list(v).flatMap((s) => {
    if (typeof s === 'string') return s.split(/\r?\n|<\/(?:p|li)>|<br\s*\/?>/i).map(clean)
    if (s?.itemListElement) return stepsOf(s.itemListElement)
    return [clean(s?.text ?? s?.name)]
  }).filter(Boolean)
}

const numbered = (steps) => steps.map((s, i) => `${i + 1}. ${s}`).join('\n')

/** The first Recipe in the page's JSON-LD, or `null` when the page has none with ingredients. */
export function fromJsonLd(html, url) {
  const blocks = String(html ?? '').matchAll(/<script[^>]*type\s*=\s*["']?application\/ld\+json["']?[^>]*>([\s\S]*?)<\/script>/gi)
  for (const [, body] of blocks) {
    let data
    try {
      data = JSON.parse(body.trim())
    } catch {
      continue
    }
    const r = findRecipe(data)
    const ingredients = list(r?.recipeIngredient).map(clean).filter(Boolean).map(parseLine)
    if (!ingredients.length) continue
    const yields = list(r.recipeYield).map((y) => /\d+/.exec(String(y))?.[0]).find(Boolean)
    const tags = [...list(r.keywords), ...list(r.recipeCategory), ...list(r.recipeCuisine)]
      .flatMap((t) => String(t).split(','))
      .map((t) => clean(t).toLowerCase())
      .filter(Boolean)
    return {
      name: clean(r.name) || 'Recipe',
      servings: yields ? Number(yields) : null,
      ingredients,
      steps_md: numbered(stepsOf(r.recipeInstructions)),
      source_url: url ?? '',
      tags: [...new Set(tags)],
    }
  }
  return null
}

const HEADINGS = { ingredients: 'ingredients', ingredience: 'ingredients', suroviny: 'ingredients', steps: 'steps', postup: 'steps', method: 'steps' }
const SERVINGS = /^(?:(?:servings|serves|portions|porce|porci)\s*:?\s*(\d+)|(?:for|pro)\s+(\d+)\s+(?:people|persons|osob\w*|lid\w*))$/
const TAGS = /^(?:tags|stitky)\s*:\s*(.+)$/

/** A recipe that was said or pasted: lines under "ingredients"/"suroviny" and "steps"/"postup". */
export function fromText(text) {
  const out = { name: '', servings: null, ingredients: [], steps_md: '', source_url: '', tags: [] }
  const steps = []
  let section = ''
  for (const raw of String(text ?? '').split(/\r?\n/)) {
    const line = raw.replace(/^#+\s*/, '').trim()
    if (!line) continue
    const key = fold(line).replace(/:$/, '')
    if (Object.hasOwn(HEADINGS, key)) {
      section = HEADINGS[key]
      continue
    }
    const serves = SERVINGS.exec(key)
    const tags = TAGS.exec(fold(line))
    if (serves) out.servings = Number(serves[1] ?? serves[2])
    else if (tags) out.tags = tags[1].split(',').map((t) => t.trim()).filter(Boolean)
    else if (section === 'ingredients') out.ingredients.push(parseLine(line))
    else if (section === 'steps') steps.push(line.replace(/^(?:\d+[.)]|[-*•])\s+/, ''))
    else out.name ||= line
  }
  out.name ||= 'Recipe'
  out.steps_md = numbered(steps)
  return out
}

/** The recipe for `people`. A recipe that does not say how many it serves is left as written. */
export function scaleRecipe(r, people) {
  if (!(r.servings > 0) || !(people > 0)) return r
  return { ...r, servings: people, ingredients: r.ingredients.map((i) => scale(i, people / r.servings)) }
}

const blocked = new BlockList()
for (const [net, bits] of [
  ['0.0.0.0', 8], ['10.0.0.0', 8], ['100.64.0.0', 10], ['127.0.0.0', 8], ['169.254.0.0', 16], ['172.16.0.0', 12],
  ['192.0.0.0', 24], ['192.0.2.0', 24], ['192.168.0.0', 16], ['198.18.0.0', 15], ['198.51.100.0', 24], ['203.0.113.0', 24], ['224.0.0.0', 3],
]) blocked.addSubnet(net, bits, 'ipv4')
for (const [net, bits] of [['2001::', 32], ['2001:db8::', 32], ['2002::', 16]]) blocked.addSubnet(net, bits, 'ipv6')
const global6 = new BlockList()
global6.addSubnet('2000::', 3, 'ipv6')

/** Is this an address on the public internet? For IPv6 only global unicast counts. */
export function isPublicAddress(address) {
  const kind = isIP(address)
  if (kind === 4) return !blocked.check(address, 'ipv4')
  return kind === 6 && global6.check(address, 'ipv6') && !blocked.check(address, 'ipv6')
}

const MAX_BODY = 2_000_000

/**
 * The HTML of a public page. Private addresses are refused on every redirect hop, the wait is
 * bounded and the body is capped. `deps`: `fetch`, `resolve(host)`, for tests.
 */
export async function fetchPage(raw, deps = {}) {
  const doFetch = deps.fetch ?? ((...a) => globalThis.fetch(...a))
  const resolve = deps.resolve ?? (async (host) => (await lookup(host, { all: true })).map((a) => a.address))
  const signal = AbortSignal.timeout(20_000)
  let url = new URL(String(raw).trim())
  for (let hop = 0; hop <= 5; hop++) {
    if (url.protocol !== 'http:' && url.protocol !== 'https:') throw new Error('Only http and https addresses can be read.')
    const host = url.hostname.replace(/^\[|\]$/g, '')
    const found = isIP(host) ? [host] : await resolve(host)
    if (!found.length || !found.every(isPublicAddress)) throw new Error(`${url.host} is not a public website, so I did not read it.`)
    const res = await doFetch(url.href, { redirect: 'manual', signal, headers: { 'user-agent': 'Alexia kitchen (personal use)', accept: 'text/html' } })
    const where = res.status >= 300 && res.status < 400 ? res.headers.get('location') : null
    if (where) {
      url = new URL(where, url)
      continue
    }
    if (!res.ok) throw new Error(`${url.host} answered ${res.status}.`)
    const decoder = new globalThis.TextDecoder()
    let text = ''
    let size = 0
    for await (const chunk of res.body ?? []) {
      text += decoder.decode(chunk, { stream: true })
      size += chunk.length
      if (size >= MAX_BODY) break
    }
    return text
  }
  throw new Error(`${url.host} kept redirecting, so I stopped.`)
}
