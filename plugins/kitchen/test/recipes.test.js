// SPDX-License-Identifier: AGPL-3.0-only
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { expect, test } from 'vitest'
import { fetchPage, fromJsonLd, fromText, isPublicAddress, scaleRecipe } from '../recipes.js'

const html = readFileSync(join(dirname(fileURLToPath(import.meta.url)), 'fixtures', 'recipe.html'), 'utf8')

test('jsonld_recipe_read', () => {
  const r = fromJsonLd(html, 'https://example.org/soup')
  expect(r.name).toBe('Lentil & carrot soup')
  expect(r.servings).toBe(4)
  expect(r.ingredients).toContainEqual({ item: 'red lentils', qty: 200, unit: 'g' })
  expect(r.ingredients).toContainEqual({ item: 'water', qty: 1000, unit: 'ml' })
  expect(r.steps_md).toBe('1. Chop the carrots.\n2. Boil everything.')
  expect(r.tags).toEqual(['soup', 'vegan'])
  expect(r.source_url).toBe('https://example.org/soup')
  expect(fromJsonLd('<p>no data</p>', '')).toBeNull()
})

test('text_recipe_split', () => {
  const r = fromText('Palačinky\nPorce: 4\nSuroviny:\n- 250 g mouka\n- 2 vejce\nPostup:\n1. Smíchat.\n2. Péct.')
  expect(r.name).toBe('Palačinky')
  expect(r.servings).toBe(4)
  expect(r.ingredients).toEqual([
    { item: 'mouka', qty: 250, unit: 'g' },
    { item: 'vejce', qty: 2, unit: 'pcs' },
  ])
  expect(r.steps_md).toBe('1. Smíchat.\n2. Péct.')
})

test('scaled_to_people', () => {
  const r = fromJsonLd(html, '')
  expect(scaleRecipe(r, 2).ingredients[0]).toEqual({ item: 'red lentils', qty: 100, unit: 'g' })
  expect(scaleRecipe({ ...r, servings: null }, 2).ingredients[0].qty).toBe(200)
})

test('private_addresses_refused', async () => {
  for (const a of ['127.0.0.1', '10.1.2.3', '192.168.1.1', '::1', 'fe80::1', '::ffff:127.0.0.1']) expect(isPublicAddress(a)).toBe(false)
  expect(isPublicAddress('93.184.216.34')).toBe(true)
  const never = () => {
    throw new Error('fetched')
  }
  await expect(fetchPage('http://localhost', { fetch: never, resolve: async () => ['127.0.0.1'] })).rejects.toThrow('not a public website')
  const redirect = async () => ({ status: 302, headers: new Map([['location', 'http://192.168.0.1']]) })
  await expect(fetchPage('https://example.org', { fetch: redirect, resolve: async () => ['93.184.216.34'] })).rejects.toThrow('not a public website')
})
