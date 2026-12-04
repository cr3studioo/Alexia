// SPDX-License-Identifier: AGPL-3.0-only
import { add, fold, format } from './units.js'

/** The shopping list: merged from the plan, the pantry taken off, sorted the way a shop is laid out. */

export const AISLES = ['produce', 'dairy', 'meat', 'bakery', 'dry', 'frozen', 'other']

// Word beginnings, folded. A trailing "." means the whole word only.
const words = (s) => s.split(' ')
const has = (list, stems) => list.some((w) => stems.some((s) => (s.endsWith('.') ? w === s.slice(0, -1) : w.startsWith(s))))

export const MEAT = words('chicken beef pork bacon ham. sausage turkey lamb meat mince veal duck. salami gelatin kure kurec hovez veprov slanin sunk klobas parek parky. kruti maso. masa. mlete. mletym jehnec teleci kachn salam zelatin')
export const FISH = words('fish salmon tuna cod. shrimp prawn anchov mussel squid trout mackerel sardin ryba. ryby. rybi losos tunak tresk krevet ancovic pstruh makrel')
export const ANIMAL = words('egg. eggs. yolk milk butter. cheese cream yogurt yoghurt parmesan mozzarella feta ricotta honey vejce vajec vajic zloutek zloutk bilek bilk mlek mlec maslo. masla. maslem syr. syra. syry. syrem smetan jogurt tvaroh parmazan med. medu.')

// Checked in this order: "frozen peas" is frozen and "chicken stock" is not meat.
const TABLE = [
  ['frozen', words('frozen mrazen zmrzlin')],
  ['dry', words('stock broth bouillon vyvar bujon canned tinned konzerv passata puree protlak')],
  ['produce', words('apple banana lemon lime. orange berr strawberr tomato potato onion garlic carrot lettuce salad spinach cabbage broccoli cauliflower zucchini courgette cucumber eggplant aubergine pumpkin butternut mushroom ginger parsley basil cilantro dill. chive leek celery avocado paprika bell. chili jablk banan citron pomeranc jahod rajc rajce brambor cibul cesnek cesnek. mrkev mrkv salat spenat zeli. brokolic kvetak cuket okurk lilek dyne houb zampion zazvor petrzel bazalk kopr. pazitk porek celer')],
  ['meat', [...MEAT, ...FISH]],
  ['dairy', ANIMAL.filter((w) => !['honey', 'med.', 'medu.'].includes(w))],
  ['bakery', words('bread bun. buns. roll. rolls. baguette tortilla pita croissant chleb chleba rohlik houska housky baget bulk.')],
  ['dry', words('flour sugar salt. pepper rice pasta spaghetti noodle oat. oats. lentil bean chickpea oil. vinegar sauce spice cumin oregano yeast baking cocoa chocolate nut. nuts. almond walnut peanut honey mouk cukr sul. soli. pepr ryze ryzi testovin spaget nudl vlock cocka cocky fazol cizrn olej ocet octa omack koreni kmin drozdi kakao cokolad orech mandl arasid med. medu.')],
]

export function aisleOf(item) {
  const list = fold(item).split(/[^a-z]+/).filter(Boolean)
  return TABLE.find(([, stems]) => has(list, stems))?.[0] ?? 'other'
}

export const hasWord = (text, stems) => has(fold(text).split(/[^a-z]+/).filter(Boolean), stems)

const num = (v) => (v === null || v === undefined || v === '' ? null : Number(v))
const sortByAisle = (items) =>
  items.sort((a, b) => AISLES.indexOf(aisleOf(a.item)) - AISLES.indexOf(aisleOf(b.item)) || fold(a.item).localeCompare(fold(b.item)))

/**
 * `plan`: `[{ recipe_id }]`; `recipes`: already scaled, with `id`; `pantry`: `[{ item, qty, unit }]`
 * where no `qty` means "I have enough". Amounts that cannot be added stay on lines of their own.
 */
export function fromPlan(plan, recipes, pantry = []) {
  const byId = new Map(recipes.map((r) => [String(r.id), r]))
  const items = []
  for (const { recipe_id } of plan) {
    for (const ing of byId.get(String(recipe_id))?.ingredients ?? []) {
      const same = items.filter((i) => fold(i.item) === fold(ing.item))
      const target = same.find((i) => add(i, ing))
      if (target) Object.assign(target, add(target, ing))
      // "salt" with no amount adds nothing to a line that is already there.
      else if (ing.qty !== null || !same.length) {
        const bare = same.find((i) => i.qty === null)
        if (bare) Object.assign(bare, { qty: ing.qty, unit: ing.unit })
        else items.push({ item: ing.item, qty: ing.qty, unit: ing.unit })
      }
    }
  }
  const left = items.flatMap((i) => {
    const have = pantry.find((p) => fold(p.item) === fold(i.item))
    if (!have) return [i]
    const qty = num(have.qty)
    if (qty === null) return []
    // A line with no amount is covered by having any; amounts in different units cannot be compared.
    if (i.qty === null) return qty > 0 ? [] : [i]
    if (have.unit !== i.unit) return [i]
    const rest = Math.round((i.qty - qty) * 1000) / 1000
    return rest > 0 ? [{ ...i, qty: rest }] : []
  })
  return sortByAisle(left)
}

export const line = (i) => (i.qty === null ? i.item : `${i.item}: ${format(i)}`)

const NO_PROVIDER = -32050
const noProvider = (e) => e?.code === NO_PROVIDER || String(e?.message ?? '').includes(String(NO_PROVIDER))

/**
 * Keeps `items` as the plugin's own list (ticks survive) and offers each to `tasks.add`.
 * What was already sent is remembered, so asking twice does not write everything twice.
 */
export async function shop(items, { storage, capability, listName }) {
  const ticked = new Set((await storage.select('list')).filter((r) => Number(r.done)).map((r) => `${fold(r.item)}|${line({ ...r, qty: num(r.qty) })}`))
  await storage.delete('list', { all: true })
  for (const i of items) {
    const done = ticked.has(`${fold(i.item)}|${line(i)}`) ? 1 : 0
    await storage.insert('list', { item: i.item, qty: i.qty === null ? '' : String(i.qty), unit: i.unit, done })
  }

  const sent = new Set((await storage.get('sent')) ?? [])
  let added = 0
  let problem = ''
  let absent = false
  for (const i of items) {
    const text = line(i)
    if (sent.has(`${listName}|${text}`)) continue
    try {
      const res = await capability('tasks.add', { text, list: listName })
      if (res?.isError) {
        problem = res.content?.map((c) => c.text).join(' ') || 'The to-do list refused it.'
        break
      }
      sent.add(`${listName}|${text}`)
      added++
    } catch (e) {
      if (noProvider(e)) absent = true
      else problem = String(e?.message ?? e)
      break
    }
  }
  // Only what is still wanted is remembered: an item that left the list may be sent again later.
  const wanted = new Set(items.map((i) => `${listName}|${line(i)}`))
  await storage.set('sent', [...sent].filter((k) => wanted.has(k)))
  return { added, absent, problem }
}

/** Rows of the own `list` table as items, in shop order. */
export const listed = async (storage) =>
  sortByAisle((await storage.select('list')).map((r) => ({ item: String(r.item), qty: num(r.qty), unit: String(r.unit ?? ''), done: Boolean(Number(r.done)) })))
