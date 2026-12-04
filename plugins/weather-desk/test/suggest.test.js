// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { suggestions } from '../suggest.js'

const HOUR = 3_600_000
// Wednesday 2 December 2026, UTC.
const midnight = Date.UTC(2026, 11, 2)
const at = (hour) => midnight + hour * HOUR
const hours = (over = () => ({}), start = midnight) =>
  Array.from({ length: 48 }, (_, i) => ({ at: start + i * HOUR, tempC: 8, rainMm: 0, rainChance: 0, windKmh: 5, code: 1, ...over(i) }))
const calm = { hours: hours(), daily: [{ date: '2026-12-02', minC: 5, maxC: 10, rainMm: 0 }] }
const wet = { ...calm, hours: hours((i) => (i === 15 ? { rainMm: 1, rainChance: 70 } : {})) }
const event = { id: 'e1', title: 'Dentist', start: new Date(at(14)).toISOString(), location: 'Main Street 4' }

test('umbrella_for_event_with_location', () => {
  const [one] = suggestions({ forecast: wet, events: [event], now: at(9) })
  expect(one).toMatchObject({
    key: 'weather:umbrella:e1',
    text: 'Take an umbrella for Dentist at 14:00: rain likely.',
    urgency: 'normal',
    notBefore: at(12),
  })
  expect(suggestions({ forecast: calm, events: [event], now: at(9) })).toEqual([])
})

test('no_umbrella_for_online_event', () => {
  for (const location of ['https://meet.example/abc', 'Zoom', 'Microsoft Teams Meeting', '', undefined]) {
    expect(suggestions({ forecast: wet, events: [{ ...event, location }], now: at(9) })).toEqual([])
  }
})

test('frost_only_after_17', () => {
  const frost = { ...calm, hours: hours((i) => (i === 28 ? { tempC: -3 } : {})) }
  expect(suggestions({ forecast: frost, now: at(16) })).toEqual([])
  const [one] = suggestions({ forecast: frost, now: at(17) })
  expect(one).toMatchObject({ key: 'weather:frost:2026-12-02', text: 'Frost tonight (-3°C).', urgency: 'low' })
})

test('storm_is_normal', () => {
  const storm = { ...calm, hours: hours((i) => (i === 15 ? { code: 96 } : {})) }
  const [one] = suggestions({ forecast: storm, now: at(9) })
  expect(one).toMatchObject({ key: 'weather:storm:2026-12-02', urgency: 'normal' })
})

test('one_weekend_suggestion', () => {
  const saturday = Date.UTC(2026, 11, 5)
  const forecast = {
    hours: hours(() => ({}), saturday),
    daily: [
      { date: '2026-12-05', minC: 9, maxC: 18, rainMm: 0 },
      { date: '2026-12-06', minC: 9, maxC: 19, rainMm: 0 },
    ],
  }
  const keys = (now) => suggestions({ forecast, now }).map((s) => s.key)
  expect(keys(saturday - 4 * HOUR)).toEqual(['weather:weekend:2026-12-05'])
  // Sunday keeps Saturday's key, so a closed one stays closed.
  expect(keys(saturday + 20 * HOUR)).toEqual(['weather:weekend:2026-12-05'])
})

test('suggest_off_silent', () => {
  expect(suggestions({ forecast: wet, events: [event], now: at(9), suggest: false })).toEqual([])
})

test('missing_forecast_says_nothing', () => {
  expect(suggestions({ forecast: undefined, events: [event], now: at(9) })).toEqual([])
  expect(suggestions({ forecast: { hours: [], daily: [] }, events: [event], now: at(18) })).toEqual([])
})
