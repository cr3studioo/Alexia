// SPDX-License-Identifier: AGPL-3.0-only
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, expect, test } from 'vitest'
import { createComplaints, rightsFor } from '../complaint.js'

const NOW = Date.parse('2030-05-20T08:00:00Z')
const DAY = 86_400_000
const folders = []
afterEach(() => {
  for (const f of folders.splice(0)) rmSync(f, { recursive: true, force: true })
})

/** A desk with one stored order and a fake account that records every capability call. */
function setup({ shop = 'shop.example' } = {}) {
  const calls = []
  const prompts = []
  const tables = {
    orders: [{ rowid: 1, shop, number: '555123', stage: 'delivered', mail_id: 'm1', first_at: NOW - 9 * DAY, delivered_at: NOW - 5 * DAY, total: 0, currency: '', items_json: '' }],
    drafts: [],
  }
  const folder = mkdtempSync(join(tmpdir(), 'complaint-'))
  folders.push(folder)
  const complaints = createComplaints({
    capability: async (cap, args) => {
      calls.push(cap)
      if (cap === 'mail.list') return { structuredContent: { messages: [] } }
      if (cap === 'mail.read' && args.id === 'm1') {
        return { structuredContent: { from: `Shop <noreply@${shop}>`, reply_to: `help@${shop}`, subject: 'Order 555123', text: 'Thanks.' } }
      }
      throw new Error(`unexpected capability ${cap}`)
    },
    sample: async (text) => {
      prompts.push(text)
      return 'The letter.'
    },
    storage: {
      select: async (t, { where }) => tables[t].filter((r) => Object.entries(where).every(([k, v]) => r[k] === v)),
      insert: async (t, row) => void tables[t].push(row),
      get: async () => undefined,
      set: async () => {},
    },
    dir: async () => folder,
    now: () => NOW,
  })
  return { complaints, calls, prompts, tables, folder }
}

test('withdrawal_inside_14_days_cites_law', () => {
  const lines = rightsFor('withdrawal', { country: 'CZ', deliveredAt: NOW - 5 * DAY, now: NOW }).join(' ')
  expect(lines).toContain('runs until 2030-05-29')
  expect(lines).toContain('2011/83/EU')
  expect(lines).toContain('§ 1829')
  expect(lines).toContain('§ 1831')
})

test('withdrawal_after_14_days_says_so', () => {
  const lines = rightsFor('withdrawal', { deliveredAt: NOW - 20 * DAY, now: NOW }).join(' ')
  expect(lines).toContain('period ended on 2030-05-14')
  expect(lines).not.toContain('§')
})

test('defect_within_24_months', () => {
  const inside = rightsFor('defect', { country: 'CZ', deliveredAt: Date.parse('2029-01-10T00:00:00Z'), now: NOW }).join(' ')
  expect(inside).toContain('until 2031-01-10')
  expect(inside).toContain('§ 2165')
  const outside = rightsFor('defect', { deliveredAt: Date.parse('2027-01-10T00:00:00Z'), now: NOW }).join(' ')
  expect(outside).toContain('ended on 2029-01-10')
})

test('draft_goes_to_draft_store_not_sent', async () => {
  const { complaints, calls, tables, folder } = setup()
  const draft = await complaints.draftComplaint({ shop: 'shop.example', number: '555123', kind: 'defect', details: 'it leaks' })
  expect(draft.to).toBe('help@shop.example')
  expect(tables.drafts).toMatchObject([{ id: draft.id, mail_id: 'm1', recipient: 'help@shop.example', text: 'The letter.', state: 'draft' }])
  expect(readFileSync(join(folder, 'drafts', `${draft.id}.txt`), 'utf8')).toContain('The letter.')
  expect(calls).not.toContain('mail.send')
  await expect(complaints.draftComplaint({ shop: 'shop.example', number: '999', kind: 'defect' })).rejects.toThrow('no order')
})

test('czech_shop_gets_czech_letter', async () => {
  const { complaints, prompts } = setup({ shop: 'obchod.cz' })
  const draft = await complaints.draftComplaint({ shop: 'obchod.cz', number: '555123', kind: 'withdrawal' })
  expect(draft.subject).toBe('Odstoupení od smlouvy – objednávka č. 555123')
  expect(prompts.at(-1)).toContain('Write it in Czech')
  expect(prompts.at(-1)).toContain('§ 1829')
  expect(prompts.at(-1)).toContain('555123')
})
