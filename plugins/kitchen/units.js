// SPDX-License-Identifier: AGPL-3.0-only

/** Amounts in Czech and English. Pure: no storage, no network, no clock. */

/** Lower case without accents, so "Lžíce" and "lzice" are one word. */
export const fold = (s) => String(s ?? '').normalize('NFD').replace(/\p{M}/gu, '').toLowerCase().trim()

// [canonical unit, factor, spellings (folded)]
const UNITS = [
  ['g', 1, 'g gr gram grams gramu gramy'],
  ['g', 1000, 'kg kilo kila kilogram kilograms kilogramu kilogramy'],
  ['ml', 1, 'ml milliliter milliliters millilitre millilitres mililitr mililitru mililitry'],
  ['ml', 100, 'dl deci decilitr decilitry decilitru'],
  ['ml', 1000, 'l litr litry litru liter liters litre litres'],
  ['tbsp', 1, 'tbsp tbs tablespoon tablespoons lzice lzici lzic'],
  ['tsp', 1, 'tsp teaspoon teaspoons lzicka lzicky lzicku lzicek'],
  ['pcs', 1, 'ks kus kusy kusu pcs pc piece pieces'],
  ['cup', 1, 'cup cups hrnek hrnky hrnku hrnecek hrnecky'],
  ['clove', 1, 'clove cloves strouzek strouzky strouzku'],
]
const BY_WORD = new Map(UNITS.flatMap(([unit, factor, words]) => words.split(' ').map((w) => [w, { unit, factor }])))
const FRACTIONS = { '½': 0.5, '⅓': 1 / 3, '⅔': 2 / 3, '¼': 0.25, '¾': 0.75, '⅛': 0.125 }
const round = (n) => Math.round(n * 1000) / 1000

const NUMBER = String.raw`(?:\d+\s+\d+\/\d+|\d+\/\d+|\d+(?:[.,]\d+)?\s*[½⅓⅔¼¾⅛]?|[½⅓⅔¼¾⅛])`
// A range ("2-3") counts as its upper end: better to buy enough.
const AMOUNT = new RegExp(String.raw`^\s*(?:${NUMBER}\s*[-–]\s*)?(${NUMBER})\s*`)

function toNumber(text) {
  let total = 0
  for (const part of text.replace(/([½⅓⅔¼¾⅛])/, ' $1').trim().split(/\s+/)) {
    if (part in FRACTIONS) total += FRACTIONS[part]
    else if (part.includes('/')) {
      const [a, b] = part.split('/').map(Number)
      total += b ? a / b : 0
    } else total += Number(part.replace(',', '.'))
  }
  return total
}

/**
 * One ingredient line as `{ item, qty, unit }`. No number means `qty: null`; a number with no
 * known unit counts pieces, so "2 eggs" and "1 ks eggs" can be added.
 */
export function parseLine(line) {
  const text = String(line ?? '').replace(/^\s*(?:[-*•–]\s+)/, '').replace(/\s+/g, ' ').trim()
  const amount = AMOUNT.exec(text)
  if (!amount) return { item: text, qty: null, unit: '' }
  const rest = text.slice(amount[0].length)
  const word = /^(\p{L}+)\.?(?=\s|$)/u.exec(rest)
  const known = word ? BY_WORD.get(fold(word[1])) : undefined
  const item = (known ? rest.slice(word[0].length) : rest).trim().replace(/^of\s+/i, '')
  return { item, qty: round(toNumber(amount[1]) * (known?.factor ?? 1)), unit: known?.unit ?? 'pcs' }
}

/** "200 g" → `{ qty: 200, unit: 'g' }`; kilograms, litres and decilitres come back as g or ml. */
export function parseQty(text) {
  const { qty, unit } = parseLine(text)
  return { qty, unit }
}

/** The sum of two amounts, or `null` when they cannot be added. */
export function add(a, b) {
  if (a.qty === null || b.qty === null || a.unit !== b.unit) return null
  return { qty: round(a.qty + b.qty), unit: a.unit }
}

export const scale = (q, factor) => ({ ...q, qty: q.qty === null ? null : round(q.qty * factor) })

/** An amount as a person writes it; empty when there is no number. */
export function format({ qty, unit }) {
  if (qty === null) return ''
  const big = qty >= 1000 && (unit === 'g' ? 'kg' : unit === 'ml' ? 'l' : '')
  const n = Math.round((big ? qty / 1000 : qty) * 100) / 100
  return `${n} ${big || unit}`
}
