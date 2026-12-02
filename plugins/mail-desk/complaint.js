// SPDX-License-Identifier: AGPL-3.0-only
import { randomBytes } from 'node:crypto'
import { mkdir, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { addressIn, cardText, cleanDraft, styleCard } from './voice.js'

/**
 * Complaint, return and refund mail about one order. It only writes a draft, into the same
 * folder and `drafts` table as `draft_reply`; `send_draft` is the one way out, and the mail
 * account asks the owner there. The legal lines are information, not advice.
 */

export const KINDS = ['withdrawal', 'defect', 'late', 'refund_missing', 'wrong_item']

const DAY = 86_400_000
const day = (ms) => new Date(ms).toISOString().slice(0, 10)

/** The same day of the month, `months` later. */
const monthsAfter = (ms, months) => new Date(ms).setUTCMonth(new Date(ms).getUTCMonth() + months)

/** The rights that apply, one plain sentence each, with its citation. */
export function rightsFor(kind, { country, orderedAt, deliveredAt, now = Date.now() } = {}) {
  const cz = country === 'CZ'
  const cite = (eu, czech) => (cz && czech ? `${eu}; ${czech}` : eu)
  const lines = []
  if (kind === 'withdrawal') {
    const law = cite('Directive 2011/83/EU, Article 9', '§ 1829 občanského zákoníku')
    if (!deliveredAt) lines.push(`A distance purchase can be withdrawn from until 14 days after delivery (${law}).`)
    else if (Math.floor((now - deliveredAt) / DAY) <= 14)
      lines.push(`The goods were delivered on ${day(deliveredAt)}, so the 14-day withdrawal period runs until ${day(deliveredAt + 14 * DAY)} (${law}).`)
    else lines.push(`The 14-day withdrawal period ended on ${day(deliveredAt + 14 * DAY)}, so the right to withdraw has likely passed (${law}).`)
    lines.push(`The seller must refund within 14 days of the withdrawal, and may wait until the goods are back or proven sent (${cite('Directive 2011/83/EU, Article 13', '§ 1831 občanského zákoníku')}).`)
  } else if (kind === 'defect' || kind === 'wrong_item') {
    const law = cite('Directive (EU) 2019/771, Article 10', '§ 2165 občanského zákoníku')
    const what = kind === 'defect' ? 'A defect' : 'Goods that are not what was ordered are a defect, and one'
    if (deliveredAt && now > monthsAfter(deliveredAt, 24)) lines.push(`The 24-month legal guarantee ended on ${day(monthsAfter(deliveredAt, 24))} (${law}).`)
    else lines.push(`${what} that shows within 24 months of delivery can be claimed from the seller${deliveredAt ? `, here until ${day(monthsAfter(deliveredAt, 24))}` : ''} (${law}).`)
  } else if (kind === 'late') {
    lines.push(
      `Unless another date was agreed, goods must be delivered within 30 days of the order${orderedAt ? ` of ${day(orderedAt)}` : ''}; the buyer can set an additional period and then end the contract (Directive 2011/83/EU, Article 18).`,
    )
  } else if (kind === 'refund_missing') {
    lines.push(`After a withdrawal the refund is due within 14 days (${cite('Directive 2011/83/EU, Article 13', '§ 1831 občanského zákoníku')}).`)
  }
  return lines
}

/** The prompt that writes one complaint. */
export function draftPrompt({ order, kind, details, lang, rights, card }) {
  const style = cardText(card)
  const asks = {
    withdrawal: 'withdraw from the contract and get the money back',
    defect: 'claim a defect and ask for repair, replacement or a refund',
    late: 'complain that the order is late and ask for delivery or a refund',
    refund_missing: 'ask for the refund that has not arrived',
    wrong_item: 'complain that the wrong item arrived and ask for the right one or a refund',
  }
  return (
    `Write the owner’s email to the shop ${order.shop}, as the owner, in their own voice, to ${asks[kind]}.\n` +
    `Write it in ${lang === 'cs' ? 'Czech' : 'English'}. Be polite and firm. Ask for one specific remedy and a date to answer by.\n` +
    'State the order number and the dates, and cite the rights below as written there. Do not invent facts or other laws. ' +
    'Answer with the email’s text only: no subject line, no notes.\n\n' +
    (style ? `How the owner writes:\n${style}\n\n` : '') +
    `Order number: ${order.number}\n` +
    (order.first_at ? `Ordered (first mail): ${day(order.first_at)}\n` : '') +
    (order.delivered_at ? `Delivered: ${day(order.delivered_at)}\n` : '') +
    (order.total ? `Total: ${order.total} ${order.currency}\n` : '') +
    (order.items_json ? `Items: ${JSON.parse(order.items_json).join('; ')}\n` : '') +
    (details ? `What the owner says: ${details}\n` : '') +
    `\nRights that apply:\n${rights.map((r) => `- ${r}`).join('\n')}`
  )
}

const SUBJECTS = {
  en: { withdrawal: 'Withdrawal from contract', defect: 'Complaint about a defect', late: 'Late delivery', refund_missing: 'Missing refund', wrong_item: 'Wrong item delivered' },
  cs: { withdrawal: 'Odstoupení od smlouvy', defect: 'Reklamace vady', late: 'Nedodané zboží', refund_missing: 'Nevrácené peníze', wrong_item: 'Reklamace: chybné zboží' },
}

const fail = (message) => {
  const error = new Error(message)
  error.forOwner = true
  return error
}

/** `draft_complaint`, with everything outside passed in, as `createReplies` in `voice.js`. */
export function createComplaints({ capability, sample, storage, dir, now = Date.now, random = randomBytes }) {
  return {
    async draftComplaint({ shop, number, kind, details } = {}) {
      if (!KINDS.includes(kind)) throw fail(`Which kind of complaint? One of: ${KINDS.join(', ')}.`)
      const where = { shop: String(shop ?? '').trim().toLowerCase(), number: String(number ?? '').trim().toUpperCase() }
      const [order] = await storage.select('orders', { where, limit: 1 })
      if (!order) throw fail('There is no order with that shop and number.')

      const read = await capability('mail.read', { id: order.mail_id, headers: true })
      const mail = !read?.isError && read?.structuredContent
      if (!mail) throw fail('The order mail could not be read.')
      const to = addressIn(mail.reply_to) || addressIn(mail.from)
      if (to === '') throw fail('Alexia could not tell where to write: the order mail has no sender address.')

      const cz = order.shop.endsWith('.cz') || /objednávk/iu.test(`${mail.subject ?? ''}\n${mail.text ?? ''}`)
      const lang = cz ? 'cs' : 'en'
      const rights = rightsFor(kind, { country: cz ? 'CZ' : undefined, orderedAt: order.first_at, deliveredAt: order.delivered_at || undefined, now: now() })

      let card
      try {
        card = await styleCard({ capability, sample, storage, now })
      } catch {
        card = undefined
      }
      const said = typeof details === 'string' ? details.trim().slice(0, 1_000) : ''
      const text = cleanDraft(await sample(draftPrompt({ order, kind, details: said, lang, rights, card }), 'You write emails in the owner’s own voice.'))
      if (text === '') throw fail('No draft came back. Try again.')

      const subject = `${SUBJECTS[lang][kind]} – ${lang === 'cs' ? 'objednávka č.' : 'order'} ${order.number}`
      const draftId = `d${random(6).toString('hex')}`
      const folder = join(await dir(), 'drafts')
      await mkdir(folder, { recursive: true })
      await writeFile(join(folder, `${draftId}.txt`), `To: ${to}\nSubject: ${subject}\n\n${text}\n`, 'utf8')
      await storage.insert('drafts', { id: draftId, mail_id: order.mail_id, recipient: to, subject, text, state: 'draft', at: now() })
      return { id: draftId, to, subject, text, rights }
    },
  }
}
