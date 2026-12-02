// SPDX-License-Identifier: AGPL-3.0-only
/** Reading prices out of pages. No I/O of its own: the network, search and storage are handed in. */

export const NO_SEARCH = "I can't search the web from here."
const KEEP_MS = 24 * 60 * 60_000
const SHOP_PAGES = 6

/** One row per comparator, so a site change is a one-line fix. Each pattern's first group is the value. */
export const SELECTORS = {
  heureka: {
    offer: /<(?:section|div|li)\b[^>]*class="(?:[^"]*\s)?c-offer(?:\s[^"]*)?"/i,
    shop: /class="[^"]*c-offer__shop-name[^"]*"[^>]*>([\s\S]*?)<\/(?:a|span|p|div|h\d)>/i,
    price: /class="[^"]*c-offer__price[^"]*"[^>]*>([\s\S]*?)<\/(?:a|span|p|div|strong)>/i,
    link: /<a\b[^>]*href="([^"]+)"/i,
    shipping: /class="[^"]*c-offer__delivery-fee[^"]*"[^>]*>([\s\S]*?)<\/(?:a|span|p|div)>/i,
    stock: /class="[^"]*c-offer__availability[^"]*"[^>]*>([\s\S]*?)<\/(?:a|span|p|div)>/i,
  },
  zbozi: {
    offer: /<(?:section|div|li)\b[^>]*class="(?:[^"]*\s)?c-offer-item(?:\s[^"]*)?"/i,
    shop: /class="[^"]*c-offer-item__shop[^"]*"[^>]*>([\s\S]*?)<\/(?:a|span|p|div|h\d)>/i,
    price: /class="[^"]*c-offer-item__price[^"]*"[^>]*>([\s\S]*?)<\/(?:a|span|p|div|strong)>/i,
    link: /<a\b[^>]*href="([^"]+)"/i,
    shipping: /class="[^"]*c-offer-item__shipping[^"]*"[^>]*>([\s\S]*?)<\/(?:a|span|p|div)>/i,
    stock: /class="[^"]*c-offer-item__stock[^"]*"[^>]*>([\s\S]*?)<\/(?:a|span|p|div)>/i,
  },
}

const entities = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: ' ' }
const decode = (s) =>
  String(s).replace(/&(#x?[0-9a-f]+|\w+);/gi, (whole, name) => {
    if (name[0] !== '#') return entities[name.toLowerCase()] ?? whole
    const code = /^#x/i.test(name) ? parseInt(name.slice(2), 16) : Number(name.slice(1))
    return code <= 0x10ffff ? String.fromCodePoint(code) : whole
  })
const plain = (s) => decode(String(s ?? '').replace(/<[^>]*>/g, ' ')).replace(/\s+/g, ' ').trim()

/** The `http(s)` address, resolved against the page, or undefined. */
function webUrl(raw, base) {
  try {
    const url = new URL(raw, base)
    return url.protocol === 'http:' || url.protocol === 'https:' ? url.href : undefined
  } catch {
    return undefined
  }
}
const hostOf = (url) => new URL(url).hostname.replace(/^www\./, '')
const onHost = (url, host) => hostOf(url) === host || hostOf(url).endsWith(`.${host}`)

/** "8 490 Kč" -> 8490. A lone separator before exactly three digits groups thousands. */
export function normalisePrice(value) {
  if (typeof value === 'number') return Number.isFinite(value) && value >= 0 ? value : undefined
  const found = /\d(?:[\d.,]|\s(?=\d))*/.exec(decode(value ?? ''))
  if (!found) return undefined
  let s = found[0].replace(/\s/g, '').replace(/[.,]+$/, '')
  const last = Math.max(s.lastIndexOf('.'), s.lastIndexOf(','))
  if (last >= 0) {
    const mixed = s.includes('.') && s.includes(',')
    const decimal = mixed || s.length - last - 1 !== 3
    s = decimal ? `${s.slice(0, last).replace(/[.,]/g, '')}.${s.slice(last + 1)}` : s.replace(/[.,]/g, '')
  }
  const n = Number(s)
  return Number.isFinite(n) ? n : undefined
}

const shippingPrice = (text) => (/zdarma|free|kostenlos|gratis/i.test(text) ? 0 : normalisePrice(text))
const inStock = (text) => {
  if (/OutOfStock|SoldOut|Discontinued|není skladem|nie je skladom|vyprodáno|out of stock/i.test(text)) return false
  return /InStock|skladem|skladom|in stock/i.test(text) ? true : undefined
}
const offer = (fields) => Object.fromEntries(Object.entries(fields).filter(([, v]) => v !== undefined && v !== ''))

/** `schema.org/Offer` JSON-LD, or else the page's `og:price:amount`. */
export function offersFromJsonLd(html, url) {
  const found = []
  const walk = (node) => {
    if (Array.isArray(node)) return node.forEach(walk)
    if (!node || typeof node !== 'object') return
    if ([node['@type']].flat().some((t) => /(^|\/)Offer$/.test(String(t)))) {
      const price = normalisePrice(node.price ?? node.priceSpecification?.price)
      const link = webUrl(node.url ?? url, url)
      if (price > 0 && link) {
        found.push(offer({
          shop: plain(node.seller?.name) || hostOf(link),
          url: link,
          price,
          currency: node.priceCurrency ?? node.priceSpecification?.priceCurrency,
          shipping: normalisePrice([node.shippingDetails].flat()[0]?.shippingRate?.value),
          inStock: inStock(String(node.availability ?? '')),
        }))
      }
    }
    Object.values(node).forEach(walk)
  }
  for (const [, body] of String(html).matchAll(/<script\b[^>]*type=["']application\/ld\+json["'][^>]*>([\s\S]*?)<\/script>/gi)) {
    try {
      walk(JSON.parse(body.trim()))
    } catch {
      // One broken block does not spoil the others.
    }
  }
  if (found.length) return found
  const meta = (name) => {
    for (const [tag] of String(html).matchAll(/<meta\b[^>]*>/gi)) {
      if (new RegExp(`(?:property|name)=["'](?:og|product):${name}["']`, 'i').test(tag)) return /content=["']([^"']*)["']/i.exec(tag)?.[1]
    }
    return undefined
  }
  const price = normalisePrice(meta('price:amount'))
  const link = webUrl(url)
  return price > 0 && link ? [offer({ shop: hostOf(link), url: link, price, currency: meta('price:currency') })] : []
}

function offersFromSelectors(html, selectors, url, currency) {
  const starts = new RegExp(`(?=${selectors.offer.source})`, 'i')
  const blocks = String(html).split(starts).filter((block) => block.search(selectors.offer) === 0)
  return blocks.flatMap((block) => {
    const read = (key) => selectors[key].exec(block)?.[1]
    const shop = plain(read('shop'))
    const price = normalisePrice(plain(read('price')))
    const link = webUrl(decode(read('link') ?? url), url)
    if (!shop || !(price > 0) || !link) return []
    return [offer({ shop, url: link, price, currency, shipping: shippingPrice(plain(read('shipping'))), inStock: inStock(plain(read('stock'))) })]
  })
}

export const offersFromHeureka = (html, url = 'https://www.heureka.cz/', currency = 'CZK') =>
  offersFromSelectors(html, SELECTORS.heureka, url, currency)
export const offersFromZbozi = (html, url = 'https://www.zbozi.cz/', currency = 'CZK') =>
  offersFromSelectors(html, SELECTORS.zbozi, url, currency)

const COMPARATORS = {
  cz: [
    { host: 'heureka.cz', parse: offersFromHeureka, currency: 'CZK' },
    { host: 'zbozi.cz', parse: offersFromZbozi, currency: 'CZK' },
  ],
  sk: [{ host: 'heureka.sk', parse: offersFromHeureka, currency: 'EUR' }],
}
const PRICE_WORD = { cz: 'cena', sk: 'cena', de: 'Preis', uk: 'price UK', us: 'price' }

/**
 * Cheapest first by price plus shipping (unknown shipping counts as nothing). Other currencies
 * cannot be compared, so they follow the owner's. `avoid` is hosts; a comparator links through
 * its own address, so the shop's name is checked too.
 */
export function rank(offers, { avoid = [], currency } = {}) {
  const banned = avoid.map((h) => h.trim().toLowerCase().replace(/^https?:\/\//, '').replace(/^www\./, '').replace(/\/.*$/, '')).filter(Boolean)
  const total = (o) => o.price + (o.shipping ?? 0)
  const foreign = (o) => (currency && o.currency !== currency ? 1 : 0)
  const seen = new Set()
  return offers
    .filter((o) => !banned.some((h) => onHost(o.url, h) || o.shop.toLowerCase().replace(/^www\./, '') === h))
    .sort((a, b) => foreign(a) - foreign(b) || String(a.currency).localeCompare(String(b.currency)) || total(a) - total(b))
    .filter((o) => {
      const key = `${o.shop.toLowerCase()}|${o.price}|${o.currency}`
      if (seen.has(key)) return false
      seen.add(key)
      return true
    })
}

/** Is this the "nothing provides it" error (-32050), as opposed to a provider that failed? */
export const noProvider = (e) => e?.code === -32050 || String(e?.message ?? '').includes('-32050')
export const said = (r) => (r?.content ?? []).map((c) => c?.text ?? '').join('\n').trim()
const fail = (text) => ({ isError: true, content: [{ type: 'text', text }] })

/** `deps`: `capability(name, args)`, `getPage(url)` -> `{ url, text }`, `settings()`, `storage`, `now()`. */
export async function findPrices(deps, { product, limit = 8 }) {
  const name = String(product ?? '').trim().slice(0, 300)
  if (!name) return fail('Which product?')
  const settings = (await deps.settings()) ?? {}
  const country = Object.hasOwn(PRICE_WORD, settings.country) ? settings.country : 'cz'
  const currency = String(settings.currency || 'CZK').trim().toUpperCase()
  const now = deps.now?.() ?? Date.now()
  const key = `${country}|${currency}|${name.toLowerCase()}`

  const [kept] = await deps.storage.select('lookups', { where: { query: key, at: { gt: now - KEEP_MS } }, order: [['at', 'desc']], limit: 1 })
  let offers = kept ? JSON.parse(kept.result_json) : undefined

  if (!offers) {
    const search = async (query) => {
      const result = await deps.capability('web.search', { query, limit: 10 })
      if (result?.isError) throw new Error(said(result) || 'The search failed.')
      return (result?.structuredContent?.results ?? []).filter((r) => webUrl(r?.url))
    }
    const read = async (url, parse) => {
      try {
        const page = await deps.getPage(url)
        return parse(page.text, page.url)
      } catch {
        return [] // A shop that does not answer is one shop fewer, not a failed lookup.
      }
    }
    const comparators = COMPARATORS[country] ?? []
    try {
      const compared = await Promise.all(comparators.map(async (c) => {
        const hit = (await search(`site:${c.host} ${name}`)).find((r) => onHost(r.url, c.host))
        if (!hit) return []
        return read(hit.url, (html, url) => {
          const listed = c.parse(html, url, c.currency)
          return listed.length ? listed : offersFromJsonLd(html, url)
        })
      }))
      offers = compared.flat()
      if (!offers.length) {
        const shops = (await search(`${name} ${PRICE_WORD[country]}`)).filter((r) => !comparators.some((c) => onHost(r.url, c.host)))
        offers = (await Promise.all(shops.slice(0, SHOP_PAGES).map((r) => read(r.url, offersFromJsonLd)))).flat()
      }
    } catch (e) {
      return fail(noProvider(e) ? NO_SEARCH : `I could not search for prices: ${String(e?.message ?? e)}`)
    }
    offers = offers.map((o) => ({ ...o, currency: o.currency ?? currency, seenAt: new Date(now).toISOString() }))
    await deps.storage.delete('lookups', { at: { lte: now - KEEP_MS } })
    // Nothing found is not kept: the next ask should look again.
    if (offers.length) await deps.storage.insert('lookups', { query: key, at: now, result_json: JSON.stringify(offers) })
  }

  // Ranked on the way out, so a changed avoid list applies to what is already cached.
  const most = Math.min(15, Math.max(1, Math.trunc(Number(limit)) || 8))
  const shown = rank(offers, { avoid: String(settings.shops_avoid ?? '').split(','), currency }).slice(0, most)
  const text = shown
    .map((o) => `${o.shop}: ${o.price} ${o.currency}${o.shipping === undefined ? ' (shipping unknown)' : ` + ${o.shipping} shipping`}, seen ${o.seenAt.slice(0, 10)} — ${o.url}`)
    .join('\n')
  return { content: [{ type: 'text', text: text || 'I found no prices on the pages I could read.' }], structuredContent: { offers: shown } }
}
