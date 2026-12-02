// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { notices } from '../fitness.js'
import { nights, shortNights } from '../sleep.js'

const at = (iso) => Date.parse(`${iso}:00Z`)
const s = (from, to, stage = 'core') => ({ kind: 'sleep', start: at(from), end: at(to), stage })

test('night_spans_midnight', () => {
  const [night, ...rest] = nights([s('2026-03-01T23:00', '2026-03-02T01:00'), s('2026-03-02T01:00', '2026-03-02T06:00', 'deep')])
  expect(rest).toEqual([])
  expect(night).toMatchObject({ date: '2026-03-02', asleepMin: 420, deepMin: 300, inBedMin: 0 })
  // An afternoon nap belongs to no night; with an offset, 18:00 local starts the next one.
  expect(nights([s('2026-03-02T15:00', '2026-03-02T16:00')])).toEqual([])
  expect(nights([s('2026-03-02T17:00', '2026-03-02T18:00')], 60)[0].date).toBe('2026-03-03')
})

test('overlaps_merged', () => {
  const [night] = nights([s('2026-03-02T00:00', '2026-03-02T04:00'), s('2026-03-02T02:00', '2026-03-02T05:00', 'asleep')])
  expect(night.asleepMin).toBe(300)
})

test('in_bed_only_without_stages', () => {
  const bed = s('2026-03-01T22:00', '2026-03-02T07:00', 'inBed')
  expect(nights([bed])[0]).toMatchObject({ asleepMin: 540, inBedMin: 540 })
  expect(nights([bed, s('2026-03-02T00:00', '2026-03-02T05:00')])[0]).toMatchObject({ asleepMin: 300, inBedMin: 0 })
})

const short = [s('2026-03-01T01:00', '2026-03-01T06:00'), s('2026-03-02T01:00', '2026-03-02T06:00')]

test('two_short_nights_noticed', () => {
  expect(shortNights(nights(short), 6)).toBe(2)
  const [item] = notices(short, {}, at('2026-03-02T09:00'))
  expect(item).toMatchObject({ key: 'life-log:sleep:2026-03-02', urgency: 'low' })
  expect(notices(short, { nudge_sleep: false }, at('2026-03-02T09:00'))).toEqual([])
})

test('missing_data_says_nothing', () => {
  expect(notices([], {}, at('2026-03-02T09:00'))).toEqual([])
  // Older than two days.
  expect(notices(short, {}, at('2026-03-06T09:00'))).toEqual([])
  // A missing night between two short ones breaks "in a row".
  expect(shortNights(nights([short[0], s('2026-03-03T01:00', '2026-03-03T06:00')]), 6)).toBe(1)
})
