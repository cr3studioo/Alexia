// SPDX-License-Identifier: AGPL-3.0-only
// Habits with a daily or weekly target, and their streaks.
import { randomUUID } from 'node:crypto'
import { RO, WRITES, fail, offsetOf, parseAt, same, say, tool } from './meds.js'
import { DAY, MIN, localDay } from './sleep.js'

const dayNumber = (ms, tz) => Math.floor((ms + tz * MIN) / DAY)
// Day 0 was a Thursday; three days on, weeks start on Monday.
const periodOf = (ms, per, tz) => (per === 'week' ? Math.floor((dayNumber(ms, tz) + 3) / 7) : dayNumber(ms, tz))

/** Periods in a row that met the target. The running period does not break a streak until it ends. */
export function streak(checks, per, target, now, tz = 0) {
  const counts = new Map()
  for (const at of checks) {
    const p = periodOf(at, per, tz)
    counts.set(p, (counts.get(p) ?? 0) + 1)
  }
  const met = new Set([...counts].filter(([, n]) => n >= target).map(([p]) => p))
  let best = 0
  for (const p of met) {
    if (met.has(p - 1)) continue
    let length = 1
    while (met.has(p + length)) length++
    best = Math.max(best, length)
  }
  const today = periodOf(now, per, tz)
  let current = 0
  for (let p = met.has(today) ? today : today - 1; met.has(p); p--) current++
  return { current, best }
}

const span = (n, per) => `${n} ${per}${n === 1 ? '' : 's'}`

export function createHabits({ storage, clock, offset = offsetOf }) {
  const active = async () => (await storage.select('habits')).filter((h) => h.active)
  const find = async (name) => (await active()).find((h) => same(h.name, name))
  const unknown = (name) => fail(`I have no habit called ${name}.`)
  const name = { type: 'string', minLength: 1, maxLength: 80 }

  /** Every active habit with its check times and streak. */
  async function state(now, tz) {
    const habits = await active()
    if (habits.length === 0) return []
    const checks = await storage.select('habit_checks')
    return habits.map((h) => {
      const at = checks.filter((c) => c.habit_id === h.id).map((c) => c.at)
      const count = at.filter((ms) => periodOf(ms, h.per, tz) === periodOf(now, h.per, tz)).length
      return { ...h, checks: at, count, done: count >= h.target, ...streak(at, h.per, h.target, now, tz) }
    })
  }

  const tools = [
    tool(
      'habit_add',
      'Track a habit with a target number of times per day or week.',
      { name, per: { type: 'string', enum: ['day', 'week'] }, target: { type: 'integer', minimum: 1, maximum: 100 } },
      ['name', 'per', 'target'],
      WRITES,
      async (args) => {
        const called = String(args.name ?? '').trim()
        if (!called || !['day', 'week'].includes(args.per) || !(Number.isInteger(args.target) && args.target >= 1)) {
          return fail('Give a name, per "day" or "week", and a target of at least 1.')
        }
        if (await find(called)) return fail(`${called} is already tracked.`)
        await storage.insert('habits', { id: randomUUID(), name: called, per: args.per, target: args.target, active: 1 })
        return say(`Tracking ${called}: ${args.target} a ${args.per}.`)
      },
    ),
    tool(
      'habit_check',
      'The owner says they did a habit.',
      { name, at: { type: 'string', description: 'HH:MM, YYYY-MM-DD or a date and time. Omit for now.' } },
      ['name'],
      WRITES,
      async (args) => {
        const habit = await find(args.name)
        if (!habit) return unknown(args.name)
        const now = clock()
        const at = parseAt(args.at, now, offset(now))
        if (at === null) return fail('I could not read that time, so nothing was written down.')
        await storage.insert('habit_checks', { habit_id: habit.id, at })
        return say(`Checked: ${habit.name}.`)
      },
    ),
    tool('habits', 'The tracked habits and their streaks.', {}, [], RO, async () => {
      const now = clock()
      const list = (await state(now, offset(now))).map((h) => ({ ...h, checks: h.checks.length }))
      const lines = list.map(
        (h) => `- ${h.name}: ${h.count}/${h.target} this ${h.per}, streak ${span(h.current, h.per)} (best ${h.best})`,
      )
      return say(lines.join('\n') || 'No habits tracked.', { habits: list })
    }),
    tool('habit_stop', 'Stop tracking a habit.', { name }, ['name'], WRITES, async (args) => {
      const habit = await find(args.name)
      if (!habit) return unknown(args.name)
      await storage.update('habits', { active: 0 }, { id: habit.id })
      return say(`Stopped tracking ${habit.name}.`)
    }),
  ]

  return {
    tools: () => tools,
    notices: () => [],

    async brief(kind, now, tz = offset(now)) {
      if (kind !== 'evening' && kind !== 'weekly') return null
      const list = await state(now, tz)
      if (list.length === 0) return null
      if (kind === 'evening') {
        return `Habits: ${list.map((h) => (h.done ? `${h.name} ✓ (${span(h.current, h.per)})` : `${h.name} —`)).join(', ')}`
      }
      const first = localDay(now - 6 * DAY, tz)
      const totals = list.map((h) => {
        const n = h.checks.filter((at) => localDay(at, tz) >= first && at <= now).length
        return `${h.name} ${n}× (streak ${span(h.current, h.per)})`
      })
      return `Habits, last 7 days: ${totals.join(', ')}`
    },
  }
}
