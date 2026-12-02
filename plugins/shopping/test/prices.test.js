// SPDX-License-Identifier: AGPL-3.0-only
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { expect, test } from 'vitest'
import { findPrices, normalisePrice, offersFromHeureka, offersFromJsonLd, offersFromZbozi, rank } from '../prices.js'

const here = dirname(fileURLToPath(import.meta.url))
const fixture = (name) => readFileSync(join(here, 'fixtures', name), 'utf8')
const offer = (shop, price, extra = {}) => ({ shop, url: `https://${shop}/p`, price, currency: 'CZK', ...extra })

test('jsonld_offer_parsed', () => {
  expect(offersFromJsonLd(fixture('jsonld.html'), 'https://www.shop.example/x')).toEqual([
    { shop: 'shop.example', url: 'https://www.shop.example/p/r1', price: 7990, currency: 'CZK', shipping: 99, inStock: true },
  ])
  const og = '<meta property="og:price:amount" content="12,50"><meta property="og:price:currency" content="EUR">'
  expect(offersFromJsonLd(og, 'https://shop.example/y')).toMatchObject([{ price: 12.5, currency: 'EUR' }])
})

test('heureka_fixture_parsed', () => {
  expect(offersFromHeureka(fixture('heureka.html'))).toEqual([
    { shop: 'Obchod Jedna', url: 'https://www.heureka.cz/exit/1', price: 8490, currency: 'CZK', shipping: 0, inStock: true },
    { shop: 'Dva & spol.', url: 'https://shop-two.example/r1', price: 8290, currency: 'CZK', shipping: 99 },
  ])
})

test('zbozi_fixture_parsed', () => {
  expect(offersFromZbozi(fixture('zbozi.html'))).toEqual([
    { shop: 'Obchod Tři', url: 'https://www.zbozi.cz/exit/9', price: 7999, currency: 'CZK', shipping: 129, inStock: false },
  ])
})

test('czech_price_normalised', () => {
  expect(normalisePrice('8 490 Kč')).toBe(8490)
  expect(normalisePrice('od 8 490,- Kč')).toBe(8490)
  expect(normalisePrice('1.299,50 €')).toBe(1299.5)
  expect(normalisePrice('$1,299.50')).toBe(1299.5)
  expect(normalisePrice('8490.00')).toBe(8490)
  expect(normalisePrice('na dotaz')).toBeUndefined()
})

test('avoided_shop_dropped', () => {
  const offers = [offer('bad.example', 1), offer('www.bad.example', 2), { ...offer('ok.example', 3), shop: 'Bad.example' }, offer('notbad.example', 4)]
  expect(rank(offers, { avoid: [' https://www.bad.example/ ', ''] }).map((o) => o.price)).toEqual([4])
})

test('sorted_by_total', () => {
  const offers = [offer('a.example', 100, { shipping: 50 }), offer('b.example', 120), offer('c.example', 1, { currency: 'EUR' }), offer('d.example', 90, { shipping: 99 })]
  expect(rank(offers, { currency: 'CZK' }).map((o) => o.shop)).toEqual(['b.example', 'a.example', 'd.example', 'c.example'])
})

function memory() {
  const rows = []
  return {
    select: async (_table, { where }) => rows.filter((r) => r.query === where.query && r.at > where.at.gt),
    insert: async (_table, row) => rows.push(row),
    delete: async () => 0,
  }
}

test('comparator pages are read, cached for 24 hours, then read again', async () => {
  const searched = []
  let now = 1_800_000_000_000
  const deps = {
    capability: async (_cap, { query }) => {
      searched.push(query)
      const host = query.startsWith('site:heureka.cz') ? 'heureka' : 'zbozi'
      return { structuredContent: { results: [{ url: `https://r1.${host}.cz/` }] } }
    },
    getPage: async (url) => ({ url, text: fixture(url.includes('heureka') ? 'heureka.html' : 'zbozi.html') }),
    settings: async () => ({ country: 'cz', currency: 'CZK' }),
    storage: memory(),
    now: () => now,
  }
  // Totals with shipping: 8128, 8389, 8490.
  const first = await findPrices(deps, { product: 'Robot R1' })
  expect(first.structuredContent.offers.map((o) => o.price)).toEqual([7999, 8290, 8490])
  await findPrices(deps, { product: 'robot r1' })
  expect(searched).toHaveLength(2)
  now += 25 * 60 * 60_000
  await findPrices(deps, { product: 'Robot R1' })
  expect(searched).toHaveLength(4)
})

test('shop pages are the fallback, and no search provider is said plainly', async () => {
  const deps = {
    capability: async () => ({ structuredContent: { results: [{ url: 'https://shop.example/x' }] } }),
    getPage: async (url) => ({ url, text: fixture('jsonld.html') }),
    settings: async () => ({ country: 'de', currency: 'CZK' }),
    storage: memory(),
  }
  expect((await findPrices(deps, { product: 'Robot R1' })).structuredContent.offers).toMatchObject([{ price: 7990 }])
  const none = { ...deps, storage: memory(), capability: async () => Promise.reject(Object.assign(new Error('none'), { code: -32050 })) }
  expect((await findPrices(none, { product: 'Robot R1' })).content[0].text).toBe("I can't search the web from here.")
})

test('private addresses are refused, also after a redirect', async () => {
  process.env.ALEXIA_PLUGIN_DIR = join(here, '..')
  const { getPage } = await import('../index.js')
  const asked = []
  const fetch = async (url) => {
    asked.push(url)
    return new globalThis.Response(null, { status: 302, headers: { location: 'http://127.0.0.1/admin' } })
  }
  const resolve = async (host) => [host === 'inside.example' ? '10.0.0.1' : '93.184.216.34']
  await expect(getPage('http://inside.example/', { fetch, resolve })).rejects.toThrow('not a public website')
  await expect(getPage('http://outside.example/', { fetch, resolve })).rejects.toThrow('not a public website')
  expect(asked).toEqual(['http://outside.example/'])
})
