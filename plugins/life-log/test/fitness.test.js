// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { brief, notices, parseSaid, week } from '../fitness.js'

const DAY = 86_400_000
const now = Date.parse('2026-03-10T12:00:00Z')
const workout = (ago, min = 30) => ({ kind: 'workout', start: now - ago * DAY - min * 60_000, end: now - ago * DAY })
const steps = (ago, value, date) => ({ id: `steps:${date}`, kind: 'steps', start: now - ago * DAY - 3_600_000, end: now - ago * DAY, value })

test('english_run_parsed', () => {
  expect(parseSaid('I ran 5 km in 28 minutes')).toEqual({ activity: 'run', distanceKm: 5, durationMin: 28 })
  expect(parseSaid('gym: 3×8 squats at 80 kg').activity).toBe('squat')
  expect(parseSaid('I read a book for 20 minutes')).toBeNull()
})

test('czech_sets_parsed', () => {
  expect(parseSaid('3x8 dřep 80 kg')).toEqual({ activity: 'squat', sets: Array(3).fill({ reps: 8, kg: 80 }) })
  expect(parseSaid('běh 5,5 km 28 min')).toEqual({ activity: 'run', distanceKm: 5.5, durationMin: 28 })
})

test('week_totals', () => {
  const rows = [workout(1), workout(3, 45), workout(9), steps(1, 4000, '2026-03-09'), steps(2, 6000, '2026-03-08')]
  expect(week(rows, now)).toEqual({ workouts: 2, minutes: 75, steps: 10_000 })
  expect(brief(rows, 'morning', now)).toBe('Moved: 1 workouts, 30 min, 4000 steps yesterday.')
  expect(brief([], 'weekly', now)).toBe('')
})

const rested = [workout(5), steps(0, 100, '2026-03-10')]

test('rest_days_noticed', () => {
  expect(notices(rested, {}, now)).toMatchObject([{ key: 'life-log:move:2026-03-05', urgency: 'low' }])
  expect(notices(rested, { rest_days: 6 }, now)).toEqual([])
  // A dead feed is not a break from exercise.
  expect(notices([workout(5)], {}, now)).toEqual([])
})

test('nudge_off_silent', () => {
  expect(notices(rested, { nudge_move: false }, now)).toEqual([])
})
