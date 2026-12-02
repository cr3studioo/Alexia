// SPDX-License-Identifier: AGPL-3.0-only
import { realAmount } from './bills.js'
import { findParcels } from './parcels.js'
import { addressIn, domainOf } from './voice.js'

/**
 * Orders, read out of shop mail. The first half is pure: text in, facts out. `createOrders`
 * keeps them in the `orders` table, with everything outside handed in. No shop or carrier is
 * ever called, and nothing here logs.
 *
 * Besides what the mail says, a row keeps `mail_id` (a complaint is addressed from that mail),
 * `delivered_at` (the legal periods start there), `notified` and `done`.
 */

const DAY = 86_400_000
const SHIPPED_LATE = 7 * DAY
const ORDERED_LATE = 10 * DAY
/** Mails one scan reads; the rest waits for the next look. */
const SCAN_MAX = 50
const SCANNED_KEY = 'orders_scanned'

const NUMBER =
  /(?<![\p{L}])(?:order(?:\s+confirmation)?(?:\s+(?:number|no\.?|id))?|číslo\s+objednávky|objednávk\p{L}*(?:\s+(?:č\.|číslo))?|č\.\s?obj\.)\s*(?:is\s+)?[:(]?\s*#?\s*([A-Z0-9][A-Z0-9/-]{2,29})/giu

function orderNumber(text) {
  for (const m of text.matchAll(NUMBER)) {
    const number = m[1].replace(/[/-]+$/, '').toUpperCase()
    if ((number.match(/\d/g) ?? []).length >= 3) return number
  }
  return undefined
}

/** What is only promised ("once it has shipped", "jakmile bude odeslána") is not yet so. */
const FUTURE =
  /(?<![\p{L}])(?:will|once|when|as soon as|after|before|to be|jakmile|až|po|bude|budou|potvrzení)(?![\p{L}])[^.!?\n]{0,60}?(?<![\p{L}])(?:shipped|ships?|dispatched|delivered|cancell?ed|refund\p{L}*|odesl\p{L}*|expedov\p{L}*|doručen\p{L}*|stornov\p{L}*)/giu

/** In order of precedence. The subject may say it in a word; the body has to say it happened. */
const STAGES = [
  [
    'refunded',
    /refund(?!\s*polic)|vrácení peněz|vrátili (?:jsme )?(?:vám )?peníze/iu,
    /(?:refund (?:has been|was) (?:issued|processed|sent|completed)|(?:we(?:'ve| have)?) (?:refunded|issued (?:a|your) refund)|(?:has|have) been refunded|vrátili jsme (?:vám )?peníze|peníze (?:jsme )?(?:vám )?(?:vrátili|odeslali zpět)|vrácení peněz (?:bylo )?(?:provedeno|odesláno))/iu,
  ],
  [
    'cancelled',
    /\bcancell?ed\b|\bcancellation\b|storno|stornov/iu,
    /(?:has been|have been|was) cancell?ed|(?:byla|bylo) (?:stornován|zrušen)\p{L}*|stornovali jsme/iu,
  ],
  [
    'delivered',
    /\bdelivered\b|(?<![\p{L}])doručen[aoy](?![\p{L}])/iu,
    /(?:has been|have been|was|is) delivered|(?:byla|bylo|byl) (?:úspěšně )?doručen\p{L}*|doručili jsme/iu,
  ],
  [
    'shipped',
    /\bshipped\b|\bdispatched\b|on its way|odeslán|odesláno|expedov|na cestě/iu,
    /(?:has|have) (?:been )?(?:shipped|dispatched)|(?:was|is) (?:shipped|dispatched)|(?:is|are) on (?:its|the) way|(?<![\p{L}])(?:odesláno|odeslána|odeslán|odeslali jsme|expedována|expedováno|expedovali jsme|předán[ao]? (?:dopravci|přepravci))/iu,
  ],
]

/** `info.alza.cz` → `alza.cz`; `x.shop.co.uk` → `shop.co.uk`. */
function shopOf(from) {
  const labels = domainOf(from).split('.').filter(Boolean)
  const keep = labels.length > 2 && ['co', 'com', 'org'].includes(labels.at(-2)) ? 3 : 2
  return labels.slice(-keep).join('.')
}

const CURRENCY = { 'kč': 'CZK', czk: 'CZK', '€': 'EUR', eur: 'EUR', $: 'USD', usd: 'USD', '£': 'GBP', gbp: 'GBP' }

function totalOf(text) {
  const m =
    /(?<![\p{L}])(?:grand total|order total|total|celkem|celková cena|k úhradě)(?![\p{L}])[^\d\n€$£]{0,20}([€$£])?\s?(\d(?:(?:[\d.,]|(?!\n)\s)*\d)?)\s?(Kč|CZK|EUR|€|USD|GBP|£|\$)?/iu.exec(
      text,
    )
  if (!m) return undefined
  const total = realAmount(m[2])
  const currency = CURRENCY[(m[1] ?? m[3] ?? '').toLowerCase()]
  return total !== undefined && currency !== undefined ? { total, currency } : undefined
}

/** One mail as an order fact, or null when it names no order number. */
export function orderFrom({ from, subject, text, at } = {}) {
  const head = String(subject ?? '')
  const body = String(text ?? '')
  const all = `${head}\n${body}`
  const shop = shopOf(from)
  const number = orderNumber(all)
  if (shop === '' || number === undefined) return null
  const saidHead = head.replace(FUTURE, ' ')
  const saidBody = body.replace(FUTURE, ' ')
  const stage = STAGES.find(([, inHead, inBody]) => inHead.test(saidHead) || inBody.test(saidBody))?.[0] ?? 'ordered'
  const items = [...body.matchAll(/^\s*\d{1,2}\s?[x×]\s+(\S.{1,80})$/gmu)].map((m) => m[1].trim()).slice(0, 10)
  const parcel = findParcels(all)[0]?.number
  return {
    shop,
    number,
    ...(items.length > 0 && { items }),
    ...totalOf(body),
    stage,
    at,
    ...(parcel !== undefined && { parcel }),
  }
}

const RANK = { ordered: 1, shipped: 2, delivered: 3, cancelled: 4, refunded: 4 }

/** One row per (shop, number). A stage only moves forward; refunded and cancelled stay. */
export function merge(rows, fact) {
  const i = rows.findIndex((r) => r.shop === fact.shop && r.number === fact.number)
  const old = i < 0 ? undefined : rows[i]
  const forward = old === undefined || RANK[fact.stage] > RANK[old.stage]
  const row = {
    ...old,
    shop: fact.shop,
    number: fact.number,
    stage: forward ? fact.stage : old.stage,
    total: old?.total || fact.total || 0,
    currency: old?.currency || fact.currency || '',
    items_json: old?.items_json || (fact.items ? JSON.stringify(fact.items) : ''),
    parcel: old?.parcel || fact.parcel || '',
    mail_id: (fact.stage === 'ordered' ? fact.mail_id : old?.mail_id) || old?.mail_id || fact.mail_id || '',
    first_at: Math.min(old?.first_at ?? fact.at, fact.at),
    last_at: forward ? fact.at : old.last_at,
    delivered_at: old?.delivered_at || (fact.stage === 'delivered' ? fact.at : 0),
    notified: forward ? 0 : old.notified,
    done: old?.done ?? 0,
  }
  return old === undefined ? [...rows, row] : rows.map((r, j) => (j === i ? row : r))
}

/** Shipped over 7 days ago and not delivered, or ordered over 10 days ago and not shipped. */
export const late = (rows, now) =>
  rows.filter(
    (r) =>
      r.done !== 1 &&
      ((r.stage === 'shipped' && now - r.last_at > SHIPPED_LATE) || (r.stage === 'ordered' && now - r.first_at > ORDERED_LATE)),
  )

const isOpen = (r) => r.done !== 1 && (r.stage === 'ordered' || r.stage === 'shipped')
const day = (ms) => new Date(ms).toISOString().slice(0, 10)
const line = (r) =>
  `${r.shop} #${r.number}: ${r.stage}${r.total ? `, ${r.total} ${r.currency}` : ''}, first mail ${day(r.first_at)}${r.parcel ? `, parcel ${r.parcel}` : ''}`

/** The orders the desk keeps. `capability` is used for `mail.read` only. */
export function createOrders({ capability, storage, now = Date.now }) {
  const all = async () => (await storage.select('orders', { limit: 500 })).sort((a, b) => b.last_at - a.last_at)

  async function save(fact) {
    const where = { shop: fact.shop, number: fact.number }
    const [old] = await storage.select('orders', { where, limit: 1 })
    const [{ rowid, ...row }] = merge(old ? [old] : [], fact)
    if (old) await storage.update('orders', row, { rowid })
    else await storage.insert('orders', row)
  }

  return {
    all,

    /** Reads mail the desk has sorted and this has not looked at yet, oldest first. */
    async scan() {
      const seen = (await storage.select('seen', { order: [['at', 'desc']], limit: 500 })).filter((r) => r.class !== 'unreadable')
      const stored = await storage.get(SCANNED_KEY)
      const done = new Set(Array.isArray(stored) ? stored : [])
      const todo = seen.filter((r) => !done.has(r.id)).reverse().slice(0, SCAN_MAX)
      for (const { id, at } of todo) {
        try {
          const read = await capability('mail.read', { id, headers: true })
          const mail = !read?.isError && read?.structuredContent
          if (!mail) continue
          const fact = orderFrom({ ...mail, at: Number(at) })
          if (fact && addressIn(mail.from) !== '') await save({ ...fact, mail_id: id })
          done.add(id)
        } catch {
          // Tried again on the next look.
        }
      }
      if (todo.length > 0) await storage.set(SCANNED_KEY, seen.map((r) => r.id).filter((id) => done.has(id)))
      // The carrier's own mail names the parcel, not the order: it can still say it arrived.
      for (const row of (await all()).filter((r) => r.stage === 'shipped' && r.parcel)) {
        const [parcel] = await storage.select('parcels', { where: { number: row.parcel }, limit: 1 })
        if (parcel?.state === 'delivered') await save({ shop: row.shop, number: row.number, stage: 'delivered', at: Number(parcel.at) })
      }
    },

    async list({ open } = {}) {
      const rows = await all()
      return (open ? rows.filter(isOpen) : rows).map((r) => ({
        shop: r.shop,
        number: r.number,
        stage: r.stage,
        total: r.total,
        currency: r.currency,
        items: r.items_json ? JSON.parse(r.items_json) : [],
        parcel: r.parcel,
        first_at: r.first_at,
        last_at: r.last_at,
        done: r.done === 1,
        text: line(r),
      }))
    },

    async orderDone({ shop, number } = {}) {
      const changed = await storage.update('orders', { done: 1 }, { shop: String(shop ?? '').toLowerCase(), number: String(number ?? '').toUpperCase() })
      return { found: changed > 0 }
    },

    async noticeItems({ now: at } = {}) {
      const when = Number.isFinite(at) ? at : now()
      return late(await all(), when)
        .filter((r) => r.notified !== 1)
        .map((r) => ({
          key: `mail-desk:order:${r.shop}:${r.number}`,
          text: `Order #${r.number} from ${r.shop} is late`,
          why: r.stage === 'shipped' ? `Shipped ${day(r.last_at)}, no delivery mail yet.` : `Ordered ${day(r.first_at)}, no shipping mail yet.`,
          urgency: 'normal',
        }))
    },

    /** Done on a late-order notice: quiet until the order moves on. */
    async noticeDone(key) {
      const m = /^mail-desk:order:([^:]+):(.+)$/.exec(String(key ?? ''))
      if (!m) return { closed: false }
      return { closed: (await storage.update('orders', { notified: 1 }, { shop: m[1], number: m[2] })) > 0 }
    },

    async briefSection({ kind, now: at } = {}) {
      if (kind !== 'morning' && kind !== 'weekly') return ''
      const rows = await all()
      const behind = new Set(late(rows, Number.isFinite(at) ? at : now()))
      const open = rows.filter(isOpen)
      return open.length === 0 ? '' : ['Orders:', ...open.map((r) => `- ${line(r)}${behind.has(r) ? ' (late)' : ''}`)].join('\n')
    },
  }
}
