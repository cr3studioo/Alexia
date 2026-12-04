// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { createOrders, late, merge, orderFrom } from '../orders.js'

const NOW = Date.parse('2030-05-20T08:00:00Z')
const DAY = 86_400_000

const mail = (over) => ({ from: 'Shop <info@mail.shop.example>', subject: '', text: '', at: NOW, ...over })
const fact = (stage, at = NOW, over = {}) => ({ shop: 'shop.example', number: '555123', stage, at, ...over })
const rowsFor = (...facts) => facts.reduce(merge, [])

test('czech_confirmation_parsed', () => {
  const got = orderFrom(
    mail({
      from: 'Obchod <objednavky@obchod.cz>',
      subject: 'Potvrzení objednávky č. 2030001234',
      text: 'Děkujeme za objednávku.\n1x Rychlovarná konvice\nCelkem: 1 299 Kč\nJakmile bude zásilka odeslána, dáme vám vědět.',
    }),
  )
  expect(got).toMatchObject({ shop: 'obchod.cz', number: '2030001234', stage: 'ordered', total: 1299, currency: 'CZK', items: ['Rychlovarná konvice'] })
})

test('english_shipped_parsed', () => {
  const got = orderFrom(mail({ subject: 'Your order has shipped', text: 'Order #AB-10042 has shipped. Total: €49.90' }))
  expect(got).toMatchObject({ shop: 'shop.example', number: 'AB-10042', stage: 'shipped', total: 49.9, currency: 'EUR' })
  // A promise is not a fact.
  expect(orderFrom(mail({ subject: 'Order #555123 received', text: 'We will email you once it has shipped. You can read our refund policy.' })).stage).toBe('ordered')
})

test('stage_never_goes_back', () => {
  const rows = rowsFor(fact('delivered', NOW - DAY), fact('shipped'), fact('ordered', NOW - 3 * DAY))
  expect(rows).toHaveLength(1)
  expect(rows[0]).toMatchObject({ stage: 'delivered', delivered_at: NOW - DAY, last_at: NOW - DAY, first_at: NOW - 3 * DAY })
})

test('refund_is_final', () => {
  const got = orderFrom(mail({ subject: 'Refund for order #555123', text: 'Your refund has been issued.' }))
  expect(got.stage).toBe('refunded')
  expect(orderFrom(mail({ subject: 'Objednávka č. 555123', text: 'Vaše objednávka byla stornována.' })).stage).toBe('cancelled')
  expect(rowsFor(fact('refunded'), fact('delivered'), fact('cancelled'))[0].stage).toBe('refunded')
})

test('parcel_attached', () => {
  const got = orderFrom(mail({ subject: 'Order #555123 shipped', text: 'Tracking: 1Z999AA10123456784' }))
  expect(got.parcel).toBe('1Z999AA10123456784')
  expect(rowsFor(fact('ordered'), got)[0]).toMatchObject({ parcel: '1Z999AA10123456784', stage: 'shipped' })
})

test('late_shipped_after_7_days', () => {
  expect(late(rowsFor(fact('shipped', NOW - 8 * DAY)), NOW)).toHaveLength(1)
  expect(late(rowsFor(fact('shipped', NOW - 6 * DAY)), NOW)).toHaveLength(0)
  expect(late(rowsFor(fact('ordered', NOW - 11 * DAY)), NOW)).toHaveLength(1)
  expect(late(rowsFor(fact('ordered', NOW - 9 * DAY)), NOW)).toHaveLength(0)
  expect(late(rowsFor(fact('delivered', NOW - 30 * DAY)), NOW)).toHaveLength(0)
})

test('not_an_order_is_null', () => {
  expect(orderFrom(mail({ subject: 'Lunch on Thursday?', text: 'In order to meet, say when. Call 777 123 456.' }))).toBeNull()
  expect(orderFrom(mail({ from: 'nobody', subject: 'Order #555123' }))).toBeNull()
})

test('scan files an order once, raises it when late, and Done quiets it', async () => {
  const tables = { seen: [{ id: 'm1', at: NOW - 12 * DAY, class: 'noise' }], orders: [], parcels: [] }
  const kv = new Map()
  const match = (row, where = {}) => Object.entries(where).every(([k, v]) => row[k] === v)
  let reads = 0
  const orders = createOrders({
    capability: async () => {
      reads += 1
      return { structuredContent: { from: 'Shop <info@shop.example>', subject: 'Order #555123', text: 'Thank you.' } }
    },
    storage: {
      select: async (t, { where } = {}) => tables[t].filter((r) => match(r, where)).map((r) => ({ ...r })),
      insert: async (t, row) => void tables[t].push({ rowid: tables[t].length + 1, ...row }),
      update: async (t, set, where) => {
        const hit = tables[t].filter((r) => match(r, where))
        for (const r of hit) Object.assign(r, set)
        return hit.length
      },
      get: async (k) => kv.get(k),
      set: async (k, v) => void kv.set(k, v),
    },
    now: () => NOW,
  })
  await orders.scan()
  await orders.scan()
  expect(reads).toBe(1)
  expect(tables.orders).toMatchObject([{ shop: 'shop.example', number: '555123', stage: 'ordered', mail_id: 'm1' }])
  expect(await orders.noticeItems({ now: NOW })).toMatchObject([{ key: 'mail-desk:order:shop.example:555123', urgency: 'normal' }])
  expect(await orders.briefSection({ kind: 'morning', now: NOW })).toContain('shop.example #555123: ordered')
  expect(await orders.noticeDone('mail-desk:order:shop.example:555123')).toEqual({ closed: true })
  expect(await orders.noticeItems({ now: NOW })).toEqual([])
  expect(await orders.orderDone({ shop: 'shop.example', number: '555123' })).toEqual({ found: true })
  expect(await orders.list({ open: true })).toEqual([])
})
