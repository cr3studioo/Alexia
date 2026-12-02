// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { fromPlan, listed, shop } from '../groceries.js'
import { week } from '../plan.js'

const recipe = (id, lines, tags = []) => ({
  id,
  name: `Dish ${id}`,
  tags,
  ingredients: lines.map(([item, qty = null, unit = '']) => ({ item, qty, unit })),
})

test('merged_across_recipes', () => {
  const recipes = [recipe(1, [['flour', 200, 'g'], ['salt']]), recipe(2, [['Flour', 1000, 'g'], ['salt', 1, 'tsp']])]
  const items = fromPlan([{ recipe_id: 1 }, { recipe_id: 2 }], recipes)
  expect(items).toEqual([
    { item: 'flour', qty: 1200, unit: 'g' },
    { item: 'salt', qty: 1, unit: 'tsp' },
  ])
})

test('pantry_subtracted', () => {
  const recipes = [recipe(1, [['flour', 500, 'g'], ['milk', 200, 'ml'], ['salt', 1, 'tsp']])]
  const pantry = [{ item: 'flour', qty: '200', unit: 'g' }, { item: 'milk', qty: '300', unit: 'ml' }, { item: 'salt', qty: '', unit: '' }]
  expect(fromPlan([{ recipe_id: 1 }], recipes, pantry)).toEqual([{ item: 'flour', qty: 300, unit: 'g' }])
})

test('sorted_by_aisle', () => {
  const names = ['napkins', 'frozen peas', 'rice', 'bread', 'chicken', 'mléko', 'cibule']
  const items = fromPlan([{ recipe_id: 1 }], [recipe(1, names.map((n) => [n]))])
  expect(items.map((i) => i.item)).toEqual(['cibule', 'mléko', 'chicken', 'bread', 'rice', 'frozen peas', 'napkins'])
})

test('no_recipe_twice_in_week', () => {
  const recipes = Array.from({ length: 9 }, (_, i) => recipe(i + 1, [['rice']]))
  const plan = week(recipes, { recent: [1] })
  expect(plan).toHaveLength(7)
  expect(new Set(plan.map((p) => p.recipe_id)).size).toBe(7)
  expect(plan.map((p) => p.recipe_id)).not.toContain(1)
  expect(week(recipes, { recent: [1] })).toEqual(plan)
  expect(week(recipes.slice(0, 3))).toHaveLength(3)
  expect(week(recipes, { pantry: [{ item: 'beans' }], days: 1 })[0].recipe_id).toBe(1)
  expect(week([...recipes, recipe(10, [['beans']])], { pantry: [{ item: 'beans' }], days: 1 })[0].recipe_id).toBe(10)
})

test('avoid_respected', () => {
  const recipes = [recipe(1, [['rice']], ['nuts']), recipe(2, [['walnuts']]), recipe(3, [['chicken']]), recipe(4, [['tofu']])]
  const ids = (options) => week(recipes, options).map((p) => p.recipe_id)
  expect(ids({ avoid: 'nuts' })).toEqual([3, 4])
  expect(ids({ diet: 'vegetarian' })).toEqual([1, 2, 4])
})

function memory() {
  const tables = {}
  const kv = new Map()
  return {
    select: async (t) => (tables[t] ?? []).map((r) => ({ ...r })),
    insert: async (t, row) => (tables[t] ??= []).push({ rowid: (tables[t]?.length ?? 0) + 1, ...row }),
    delete: async (t) => void (tables[t] = []),
    get: async (k) => kv.get(k),
    set: async (k, v) => void kv.set(k, v),
  }
}

test('tasks_add_absent_keeps_own_list', async () => {
  const storage = memory()
  const items = [{ item: 'rice', qty: 200, unit: 'g' }]
  const absent = async () => {
    throw Object.assign(new Error('nothing provides tasks.add'), { code: -32050 })
  }
  expect(await shop(items, { storage, capability: absent, listName: 'Groceries' })).toEqual({ added: 0, absent: true, problem: '' })
  expect(await listed(storage)).toEqual([{ item: 'rice', qty: 200, unit: 'g', done: false }])

  const calls = []
  const present = async (cap, args) => {
    calls.push([cap, args])
    return { content: [] }
  }
  await shop(items, { storage, capability: present, listName: 'Groceries' })
  await shop(items, { storage, capability: present, listName: 'Groceries' })
  expect(calls).toEqual([['tasks.add', { text: 'rice: 200 g', list: 'Groceries' }]])
})
