// SPDX-License-Identifier: AGPL-3.0-only
import { realpathSync } from 'node:fs'
import { pathToFileURL } from 'node:url'
import { fromJsonSchema, log, plugin } from '@alexia/sdk'
import { fromPlan, line, listed, shop } from './groceries.js'
import { suits, week } from './plan.js'
import { fetchPage, fromJsonLd, fromText, scaleRecipe } from './recipes.js'
import { fold, format, parseQty } from './units.js'

/**
 * Kitchen — the owner's recipes, a week of meals from them, and the shopping list that follows.
 * It only starts serving when run as the entry point, so importing it never attaches to stdio.
 */

const alexia = plugin()
const { storage } = alexia

const DAY = 86_400_000
const say = (text, structuredContent) => ({ content: [{ type: 'text', text }], ...(structuredContent && { structuredContent }) })
const fail = (text) => ({ isError: true, content: [{ type: 'text', text }] })

/** The local day as YYYY-MM-DD. */
const isoDay = (ms, tz = -new Date(ms).getTimezoneOffset()) => new Date(ms + tz * 60_000).toISOString().slice(0, 10)
const today = () => isoDay(Date.now())
const later = (day, n) => new Date(Date.parse(day) + n * DAY).toISOString().slice(0, 10)

async function config() {
  const s = (await alexia.settings()) ?? {}
  return {
    people: Number(s.people) > 0 ? Number(s.people) : 2,
    avoid: String(s.avoid ?? ''),
    diet: String(s.diet ?? 'any'),
    listName: String(s.list_name ?? '').trim() || 'Groceries',
  }
}

const allRecipes = async () =>
  (await storage.select('recipes')).map((r) => ({
    id: Number(r.rowid),
    name: String(r.name),
    servings: Number(r.servings) || null,
    ingredients: JSON.parse(String(r.ingredients_json)),
    steps_md: String(r.steps_md ?? ''),
    source_url: String(r.source_url ?? ''),
    tags: JSON.parse(String(r.tags_json)),
  }))

const planRows = async () => (await storage.select('plans')).map((r) => ({ rowid: Number(r.rowid), week: String(r.week), day: String(r.day), meal: String(r.meal), recipe_id: Number(r.recipe_id) }))

function showPlan(rows, recipes) {
  const name = (id) => recipes.find((r) => r.id === id)?.name ?? 'a removed recipe'
  const items = [...rows].sort((a, b) => a.day.localeCompare(b.day) || a.rowid - b.rowid)
    .map((r) => ({ day: r.day, meal: r.meal, recipe_id: r.recipe_id, name: name(r.recipe_id) }))
  return say(items.length ? items.map((i) => `- ${i.day} ${i.meal}: ${i.name}`).join('\n') : 'There is no plan yet.', { items })
}

const showList = (items, note = '') => {
  const body = items.length ? items.map((i) => `- ${line(i)}${i.done ? ' (done)' : ''}`).join('\n') : 'The shopping list is empty.'
  return say(note ? `${body}\n${note}` : body, { items })
}

const RO = { readOnlyHint: true, destructiveHint: false, openWorldHint: false }
const WRITES = { readOnlyHint: false, destructiveHint: false, idempotentHint: false, openWorldHint: false }
// These replace what was planned or listed before.
const REPLACES = { readOnlyHint: false, destructiveHint: true, idempotentHint: true, openWorldHint: false }
const schema = (properties, required = []) => fromJsonSchema({ type: 'object', properties, required })
const str = (description) => ({ type: 'string', description })

alexia.tool(
  'recipe_add',
  {
    description:
      'Keep a recipe. Give `text` (first line the name, then "Ingredients"/"Suroviny" and "Steps"/"Postup" headings, ' +
      'optionally "Servings: 4" and "Tags: a, b") or `url` of a recipe page.',
    inputSchema: schema({ text: str('The recipe as said or pasted.'), url: str('A recipe page, http or https.') }),
    annotations: { ...WRITES, openWorldHint: true },
  },
  async ({ text, url } = {}) => {
    let recipe
    if (url) {
      try {
        recipe = fromJsonLd(await fetchPage(url), url)
      } catch (e) {
        return fail(`I could not read that page: ${String(e?.message ?? e)}`)
      }
      if (!recipe) return fail('That page carries no recipe data I can read. Paste the recipe as text instead.')
    } else if (text) recipe = fromText(text)
    else return fail('Give me the recipe text or a page address.')
    if (!recipe.ingredients.length) return fail('I found no ingredients. Put them under a line saying "Ingredients" or "Suroviny".')
    const id = await storage.insert('recipes', {
      name: recipe.name,
      servings: recipe.servings ?? 0,
      ingredients_json: JSON.stringify(recipe.ingredients),
      steps_md: recipe.steps_md,
      source_url: recipe.source_url,
      tags_json: JSON.stringify(recipe.tags),
    })
    return say(`Kept "${recipe.name}" with ${recipe.ingredients.length} ingredients.`, { id })
  },
)

alexia.tool(
  'recipes',
  { description: 'The kept recipes, optionally only those matching words.', inputSchema: schema({ words: str('Words to look for.') }), annotations: RO },
  async ({ words } = {}) => {
    const wanted = fold(words).split(/\s+/).filter(Boolean)
    const items = (await allRecipes())
      .filter((r) => wanted.every((w) => fold([r.name, ...r.tags, ...r.ingredients.map((i) => i.item)].join(' ')).includes(w)))
      .map((r) => ({ id: r.id, name: r.name, tags: r.tags }))
    return say(items.length ? items.map((r) => `- #${r.id} ${r.name}`).join('\n') : 'No recipes found.', { items })
  },
)

alexia.tool(
  'recipe',
  { description: 'One recipe, scaled to the number of people in the settings.', inputSchema: schema({ id: { type: 'number' } }, ['id']), annotations: RO },
  async ({ id } = {}) => {
    const found = (await allRecipes()).find((r) => r.id === Number(id))
    if (!found) return fail('There is no recipe with that id.')
    const r = scaleRecipe(found, (await config()).people)
    const body = [
      r.name,
      r.servings ? `For ${r.servings}.` : '',
      ...r.ingredients.map((i) => `- ${[format(i), i.item].filter(Boolean).join(' ')}`),
      r.steps_md,
      r.source_url,
    ].filter(Boolean).join('\n')
    return say(body, { recipe: r })
  },
)

alexia.tool(
  'plan_week',
  {
    description: 'Plan meals from the kept recipes, starting today. Replaces what was planned for those days.',
    inputSchema: schema({
      days: { type: 'integer', minimum: 1, maximum: 14, description: 'Default 7.' },
      meals: { type: 'array', items: { type: 'string' }, description: 'Default ["dinner"].' },
    }),
    annotations: REPLACES,
  },
  async ({ days, meals } = {}) => {
    const count = Math.min(14, Math.max(1, Math.trunc(Number(days)) || 7))
    const wanted = Array.isArray(meals) && meals.length ? meals.map(String) : ['dinner']
    const { avoid, diet } = await config()
    const recipes = await allRecipes()
    const start = today()
    const old = await planRows()
    const recent = old.filter((r) => r.day < start && r.day >= later(start, -7)).map((r) => r.recipe_id)
    const plan = week(recipes, { avoid, diet, days: count, meals: wanted, pantry: await storage.select('pantry'), recent })
    if (!plan.length) return fail('No kept recipe fits the diet and what to avoid. Add some recipes first.')
    for (let d = 0; d < count; d++) {
      for (const r of old.filter((o) => o.day === later(start, d) && wanted.includes(o.meal))) await storage.delete('plans', { rowid: r.rowid })
    }
    for (const p of plan) await storage.insert('plans', { week: start, day: later(start, p.day), meal: p.meal, recipe_id: p.recipe_id })
    return showPlan((await planRows()).filter((r) => r.day >= start && r.day < later(start, count)), recipes)
  },
)

alexia.tool(
  'plan_swap',
  {
    description: 'Put another recipe on one day of the plan.',
    inputSchema: schema({ day: str('YYYY-MM-DD.'), meal: str('For example dinner.'), recipe: str('Recipe id or name.') }, ['day', 'meal', 'recipe']),
    annotations: REPLACES,
  },
  async ({ day, meal, recipe } = {}) => {
    if (!/^\d{4}-\d{2}-\d{2}$/.test(String(day))) return fail('Give the day as YYYY-MM-DD.')
    const recipes = await allRecipes()
    const found = recipes.find((r) => String(r.id) === String(recipe).replace(/^#/, '') || fold(r.name) === fold(recipe))
    if (!found) return fail('There is no such recipe.')
    const { avoid, diet } = await config()
    if (!suits(found, { avoid, diet })) return fail(`"${found.name}" does not fit the diet or what to avoid.`)
    const rows = await planRows()
    const same = rows.filter((r) => r.day === day && r.meal === String(meal))
    for (const r of same) await storage.delete('plans', { rowid: r.rowid })
    const start = same[0]?.week ?? rows.at(-1)?.week ?? String(day)
    await storage.insert('plans', { week: start, day: String(day), meal: String(meal), recipe_id: found.id })
    return say(`${day} ${meal}: ${found.name}`)
  },
)

alexia.tool(
  'plan',
  { description: 'The meal plan from today on, or the one that started on a given day.', inputSchema: schema({ week: str('The first day of a plan, YYYY-MM-DD.') }), annotations: RO },
  async ({ week: start } = {}) => {
    const rows = (await planRows()).filter((r) => (start ? r.week === start : r.day >= today()))
    return showPlan(rows, await allRecipes())
  },
)

alexia.tool(
  'pantry_set',
  {
    description: 'Note what is at home. Without qty there is enough of it; qty "0" removes it.',
    inputSchema: schema({ item: str('The ingredient, as recipes name it.'), qty: str('For example "500 g".') }, ['item']),
    annotations: REPLACES,
  },
  async ({ item, qty } = {}) => {
    const name = String(item ?? '').trim()
    if (!name) return fail('Which item?')
    const given = String(qty ?? '').trim()
    const amount = given ? parseQty(given) : { qty: null, unit: '' }
    if (given && amount.qty === null) return fail('Give the amount as a number, for example "500 g".')
    for (const r of (await storage.select('pantry')).filter((p) => fold(p.item) === fold(name))) await storage.delete('pantry', { rowid: r.rowid })
    if (amount.qty === 0) return say(`No ${name} at home.`)
    await storage.insert('pantry', { item: name, qty: amount.qty === null ? '' : String(amount.qty), unit: amount.unit })
    return say(`Noted: ${name} is at home.`)
  },
)

alexia.tool(
  'groceries',
  { description: 'Make the shopping list from the plan, minus the pantry, and put it on the to-do list.', annotations: REPLACES },
  async () => {
    const { people, listName } = await config()
    const upcoming = (await planRows()).filter((r) => r.day >= today())
    if (!upcoming.length) return fail('There is no plan yet. Plan the week first.')
    const recipes = (await allRecipes()).map((r) => scaleRecipe(r, people))
    const items = fromPlan(upcoming, recipes, await storage.select('pantry'))
    const result = await shop(items, { storage, listName, capability: (cap, args) => alexia.capability(cap, args) })
    const note = result.problem
      ? `The to-do list did not take everything: ${result.problem}`
      : result.absent ? 'No to-do list is available, so the list is kept here.'
      : result.added ? `Added ${result.added} to "${listName}".` : ''
    return showList(await listed(storage), note)
  },
)

alexia.tool('list', { description: 'The shopping list kept by Kitchen.', annotations: RO }, async () => showList(await listed(storage)))

alexia.tool(
  'list_done',
  { description: 'Tick one item off the shopping list.', inputSchema: schema({ item: str('The item.') }, ['item']), annotations: { ...WRITES, idempotentHint: true } },
  async ({ item } = {}) => {
    const rows = (await storage.select('list')).filter((r) => fold(r.item) === fold(item))
    if (!rows.length) return fail('That is not on the list.')
    for (const r of rows) await storage.update('list', { done: 1 }, { rowid: r.rowid })
    return say(`Ticked off: ${String(rows[0].item)}`)
  },
)

alexia.tool(
  'brief_section',
  {
    description: 'What is for dinner tonight, for the morning brief.',
    inputSchema: schema({ kind: str('"morning", "evening" or "weekly".'), now: { type: 'number' }, tz_offset_min: { type: 'number' } }, ['kind']),
    annotations: RO,
    _meta: { 'alexia/provides': ['brief.section'] },
  },
  async ({ kind, now, tz_offset_min } = {}) => {
    let body = ''
    if (kind === 'morning') {
      const day = isoDay(Number(now) || Date.now(), Number.isFinite(tz_offset_min) ? tz_offset_min : undefined)
      const rows = (await planRows()).filter((r) => r.day === day)
      const tonight = rows.find((r) => r.meal === 'dinner')
      const found = tonight && (await allRecipes()).find((r) => r.id === tonight.recipe_id)
      if (found) body = `Tonight: ${found.name}`
    }
    return say(body, { title: 'Kitchen', text: body })
  },
)

if (isEntry()) {
  await alexia.start()
  log.info(`${alexia.manifest.name} is ready`)
}

/** True when run as the entry point. argv[1] is resolved through links, as Node resolves import.meta.url. */
function isEntry() {
  if (!process.argv[1]) return false
  try {
    return import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href
  } catch {
    return false
  }
}

export default alexia
