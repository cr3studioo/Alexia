// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { add, parseLine, parseQty, scale } from '../units.js'

test('czech_units_parsed', () => {
  expect(parseQty('200 g')).toEqual({ qty: 200, unit: 'g' })
  expect(parseQty('2 lžíce')).toEqual({ qty: 2, unit: 'tbsp' })
  expect(parseQty('1 lžička')).toEqual({ qty: 1, unit: 'tsp' })
  expect(parseQty('3 ks')).toEqual({ qty: 3, unit: 'pcs' })
  expect(parseQty('1,5 hrnku')).toEqual({ qty: 1.5, unit: 'cup' })
  expect(parseQty('2 stroužky')).toEqual({ qty: 2, unit: 'clove' })
  expect(parseQty('2 dl')).toEqual({ qty: 200, unit: 'ml' })
  expect(parseLine('1 1/2 cups of milk')).toEqual({ item: 'milk', qty: 1.5, unit: 'cup' })
  expect(parseLine('2 eggs')).toEqual({ item: 'eggs', qty: 2, unit: 'pcs' })
  expect(parseLine('sůl')).toEqual({ item: 'sůl', qty: null, unit: '' })
})

test('grams_and_kilos_add', () => {
  expect(add(parseQty('500 g'), parseQty('1 kg'))).toEqual({ qty: 1500, unit: 'g' })
  expect(scale(parseQty('1 l'), 0.5)).toEqual({ qty: 500, unit: 'ml' })
})

test('incompatible_not_added', () => {
  expect(add(parseQty('200 g'), parseQty('1 l'))).toBeNull()
  expect(add(parseQty('1 tbsp'), parseQty('1 tsp'))).toBeNull()
  expect(add({ qty: null, unit: '' }, parseQty('1 g'))).toBeNull()
})
