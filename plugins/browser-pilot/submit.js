// SPDX-License-Identifier: AGPL-3.0-only
/**
 * Sending something from the owner's browser: read the form, ask the owner, and only on a yes
 * submit it. Both `browser_submit` and a `browser_click` on a button that reads as submitting
 * come through here, so there is one question and no way round it.
 */

export const SUBMIT_WORDS = [
  'submit', 'send', 'buy', 'buy now', 'place order', 'pay', 'pay now', 'checkout', 'order', 'confirm', 'book',
  'purchase', 'complete purchase', 'subscribe', 'payment', 'continue to payment', 'proceed to payment', 'donate',
  'odeslat', 'koupit', 'objednat', 'zaplatit', 'dokončit objednávku', 'potvrdit', 'rezervovat',
  'zakoupit', 'předplatit', 'pokračovat k platbě', 'přejít k platbě', 'platba', 'darovat',
]
export const CANNOT_ASK = "I can only submit after asking you, and I can't ask from here."
export const NO_CARDS = "I don't type card details. Finish the payment yourself on this page."
const CHANGED = 'The page changed while I was asking, so I did not submit. Read it again.'
const MASK = '••••'
const MAX_LINES = 8

const squash = (s, max = 120) => {
  const one = String(s ?? '').replace(/\s+/g, ' ').trim()
  return one.length > max ? `${one.slice(0, max)}…` : one
}

const WORDS = new RegExp(`(?<![\\p{L}\\p{N}])(${SUBMIT_WORDS.join('|').replaceAll(' ', '\\s+')})(?![\\p{L}\\p{N}])`, 'iu')
const BUTTON_TYPES = new Set(['submit', 'button', 'reset', 'image', 'checkbox', 'radio'])

/** True when a clicked element (text, aria-label, value, type=submit inside a form) reads as submitting. */
export function isSubmitLike(el) {
  const tag = String(el?.tag ?? '').toLowerCase()
  const type = String(el?.type ?? '').toLowerCase()
  // A field being clicked into sends nothing, whatever it is called.
  if (tag === 'textarea' || tag === 'select' || (tag === 'input' && !BUTTON_TYPES.has(type))) return false
  if (el?.inForm && (tag === 'button' || tag === 'input') && (type === 'submit' || type === 'image')) return true
  return [el?.text, el?.ariaLabel, el?.value].some((s) => WORDS.test(String(s ?? '').normalize('NFC')))
}

const PAYMENT =
  /card.?(number|num\b|no\b|code|expir)|(credit|debit).?card|\bcc.?(num|number|no|exp|csc|cvc|cvv)|\b(cvc|cvv|cvc2|cvv2|csc|iban)\b|security.?code|expiry|expiration|\bexp.?(date|month|year)|číslo.?(platební.?)?karty|platnost.?karty/iu

/** Card-number, CVC, expiry and IBAN-looking fields (autocomplete cc-*, names, patterns). */
export function isPaymentField(field) {
  if (/(^|\s)cc-/i.test(String(field?.autocomplete ?? ''))) return true
  // `cardCvc` and `card_cvc` both become words.
  return [field?.name, field?.id, field?.label].some((s) =>
    PAYMENT.test(String(s ?? '').replace(/([a-z])([A-Z])/g, '$1 $2').replace(/[_-]+/g, ' ')),
  )
}

/** Where the form sends, when that is not the page's own host. */
function elsewhere(form) {
  try {
    const { host } = new URL(form.action, `https://${form.host}/`)
    return host && host !== form.host ? host : undefined
  } catch {
    return undefined
  }
}

/** The owner's question. */
export function question(form, purchase) {
  const to = elsewhere(form)
  const sends = to ? `\nSends to: ${to}` : ''
  if (purchase) {
    const { merchant, total, currency } = purchase
    return `Buy at ${squash(merchant)} for ${squash(total)} ${squash(currency)}?\n${squash(form.title)} — ${form.host}${sends}`
  }
  const lines = (form.fields ?? []).map((f) => {
    const secret = f.type === 'password' || isPaymentField(f)
    return `${squash(f.label || f.name, 60)}: ${secret ? MASK : squash(f.value)}`
  })
  if (lines.length > MAX_LINES) lines.splice(MAX_LINES - 1, Infinity, `…and ${lines.length - MAX_LINES + 1} more fields`)
  const button = squash(form.target?.text || form.target?.ariaLabel || form.target?.value, 60)
  return [`Submit the form on ${form.host}?${sends}`, squash(form.title), ...(button ? [`Button: ${button}`] : []), ...lines].join('\n')
}

/** What must not move between the question and the submit. */
const sent = (form) => JSON.stringify([form.host, form.action, form.fields, form.target?.text, form.target?.value])

/**
 * elicit(message) → 'accept'|'decline'|'cancel'; submits via the extension only on 'accept'.
 * Throws an Error whose message is a sentence for the owner.
 */
export async function submit({ tab, selector, purchase, pilot, elicit }) {
  if (typeof elicit !== 'function') throw new Error(CANNOT_ASK)
  const wanted = selector === undefined ? {} : { selector }
  const form = await pilot.request('describeForm', { ...(tab !== undefined && { tabId: tab }), ...wanted })
  if (typeof form?.host !== 'string' || !Array.isArray(form.fields)) throw new Error('I could not read what would be sent.')
  // The tab that was read, not whichever is in front by the time the owner answers.
  const tabId = Number.isInteger(form.tabId) ? form.tabId : tab
  const at = tabId === undefined ? {} : { tabId }
  let said
  try {
    said = await elicit(question(form, purchase ?? null))
  } catch {
    throw new Error(CANNOT_ASK)
  }
  if (said !== 'accept') return { submitted: false, url: String(form.url ?? '') }
  const now = await pilot.request('describeForm', { ...at, ...wanted })
  if (sent(now) !== sent(form)) throw new Error(CHANGED)
  const after = await pilot.request('submitForm', { ...at, ...wanted })
  return { submitted: true, url: String(after?.url ?? '') }
}
