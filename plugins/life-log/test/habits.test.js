// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { createHabits, streak } from '../habits.js'

const DAY = 86_400_000
// A Tuesday.
const now = Date.parse('2026-03-10T12:00:00Z')
const ago = (...days) => days.map((d) => now - d * DAY)

/** The host's storage calls these tools make, in memory. */
function memory() {
  const tables = {}
  const of = (t) => (tables[t] ??= [])
  return {
    insert: async (t, row) => of(t).push({ ...row }),
    select: async (t) => of(t).map((r) => ({ ...r })),
  }
}

test('daily_streak_counts', () => {
  expect(streak(ago(0, 1, 2), 'day', 1, now)).toEqual({ current: 3, best: 3 })
  // Today is not over, so yesterday's streak still stands.
  expect(streak(ago(1, 2), 'day', 1, now)).toEqual({ current: 2, best: 2 })
})

test('missed_day_breaks_streak', () => {
  expect(streak(ago(0, 2, 3, 4), 'day', 1, now)).toEqual({ current: 1, best: 3 })
  expect(streak(ago(2, 3), 'day', 1, now)).toEqual({ current: 0, best: 2 })
})

test('weekly_target_met', () => {
  // Monday and Tuesday of this week; Sunday and Monday of the week before.
  expect(streak(ago(0, 1, 2, 8), 'week', 2, now)).toEqual({ current: 2, best: 2 })
  expect(streak(ago(0, 2, 8), 'week', 2, now)).toEqual({ current: 1, best: 1 })
})

test('evening_brief_line', async () => {
  const habits = createHabits({ storage: memory(), clock: () => now, offset: () => 0 })
  const call = (name, args) => habits.tools().find((t) => t.name === name).handler(args)
  expect(await habits.brief('evening', now, 0)).toBeNull()
  await call('habit_add', { name: 'walk', per: 'day', target: 1 })
  await call('habit_add', { name: 'read', per: 'day', target: 1 })
  await call('habit_check', { name: 'walk', at: '2026-03-09' })
  await call('habit_check', { name: 'walk' })
  expect(await habits.brief('evening', now, 0)).toBe('Habits: walk ✓ (2 days), read —')
  expect(await habits.brief('weekly', now, 0)).toContain('walk 2×')
})
