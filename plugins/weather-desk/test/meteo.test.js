// SPDX-License-Identifier: AGPL-3.0-only
import { readFileSync } from 'node:fs'
import { expect, test } from 'vitest'
import { describe, forecast, geocode } from '../meteo.js'

const fixture = JSON.parse(readFileSync(new URL('./fixtures/forecast.json', import.meta.url), 'utf8'))
const fake = (body, seen = []) => async (url) => {
  seen.push(new URL(url))
  return { ok: true, status: 200, json: async () => body }
}

test('fixture_maps_to_shape', async () => {
  const seen = []
  const first = fixture.hourly.time[0] * 1000
  const got = await forecast(49.19522, 16.60796, 3, { fetch: fake(fixture, seen), now: first + 90 * 60_000 })
  expect(seen[0].host).toBe('api.open-meteo.com')
  expect(seen[0].searchParams.get('latitude')).toBe('49.2')
  expect(seen[0].searchParams.get('longitude')).toBe('16.61')
  expect(got.hours).toHaveLength(3)
  expect(got.hours[0]).toEqual({ at: first + 3_600_000, tempC: 0.8, rainMm: 0, rainChance: 10, windKmh: 9, code: 2 })
  // Local midnight at UTC+1 is the previous day in UTC; the date must be the local one.
  expect(got.daily[0]).toEqual({ date: new Date((fixture.daily.time[0] + 3600) * 1000).toISOString().slice(0, 10), minC: -1, maxC: 4.5, rainMm: 2.1 })
  expect(new Date(fixture.daily.time[0] * 1000).getUTCHours()).toBe(23)
})

test('wmo_code_words', () => {
  expect(describe(0)).toBe('clear')
  expect(describe(63)).toBe('rain')
  expect(describe(95)).toBe('thunderstorm')
  expect(describe(1234)).toBe('unsettled')
})

test('geocode_first_hit', async () => {
  const results = [{ name: 'Brno', latitude: 49.2, longitude: 16.6 }, { name: 'Other', latitude: 1, longitude: 2 }]
  expect(await geocode('Brno', { fetch: fake({ results }) })).toEqual({ name: 'Brno', lat: 49.2, lon: 16.6 })
  expect(await geocode('Nowhere', { fetch: fake({}) })).toBeUndefined()
})
