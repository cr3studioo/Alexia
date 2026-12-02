// SPDX-License-Identifier: AGPL-3.0-only
import { ANIMAL, FISH, MEAT, hasWord } from './groceries.js'
import { fold } from './units.js'

/** A week of meals by deterministic rotation. The model may swap days afterwards. */

const textOf = (r) => [r.name, ...r.tags, ...r.ingredients.map((i) => i.item)].join(' ; ')

// shortcut: "nuts" and "ořechy" lose their ending and match anywhere; it over-avoids rather than under.
const stem = (term) => (term.length > 3 ? term.replace(/[aeiouys]$/, '') : term)

const FORBIDDEN = { vegetarian: [...MEAT, ...FISH], vegan: [...MEAT, ...FISH, ...ANIMAL], pescatarian: MEAT }
// A tag the recipe carries is trusted over the word table ("coconut milk" in a vegan recipe).
const TRUSTED = { vegetarian: ['vegetarian', 'vegan'], vegan: ['vegan'], pescatarian: ['pescatarian', 'vegetarian', 'vegan'] }

export function suits(recipe, { avoid = '', diet = 'any' } = {}) {
  const text = fold(textOf(recipe))
  const terms = fold(avoid).split(',').map((t) => t.trim()).filter(Boolean)
  if (terms.some((t) => text.includes(stem(t)))) return false
  if (!FORBIDDEN[diet]) return true
  if (recipe.tags.some((t) => TRUSTED[diet].includes(fold(t)))) return true
  return !hasWord(text, FORBIDDEN[diet])
}

/**
 * `[{ day, meal, recipe_id }]`, `day` counting from 0. No recipe comes twice within 7 days: with
 * too few recipes some days stay empty. Recipes using the pantry go first, last week's last.
 */
export function week(recipes, { avoid = '', diet = 'any', days = 7, meals = ['dinner'], pantry = [], recent = [] } = {}) {
  const have = pantry.map((p) => fold(p.item)).filter(Boolean)
  const before = new Set(recent.map(String))
  const uses = (r) => r.ingredients.filter((i) => have.includes(fold(i.item))).length
  const ranked = recipes
    .filter((r) => suits(r, { avoid, diet }))
    .sort((a, b) => before.has(String(a.id)) - before.has(String(b.id)) || uses(b) - uses(a) || a.id - b.id)

  const plan = []
  const lastDay = new Map()
  for (let day = 0; day < days; day++) {
    for (const meal of meals) {
      const free = ranked.filter((r) => !lastDay.has(r.id) || day - lastDay.get(r.id) >= 7)
      // Never used first, then the one used longest ago.
      const pick = free.find((r) => !lastDay.has(r.id)) ?? free.sort((a, b) => lastDay.get(a.id) - lastDay.get(b.id))[0]
      if (!pick) continue
      lastDay.set(pick.id, day)
      plan.push({ day, meal, recipe_id: pick.id })
    }
  }
  return plan
}
