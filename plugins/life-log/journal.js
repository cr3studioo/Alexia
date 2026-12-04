// SPDX-License-Identifier: AGPL-3.0-only
// The journal is the most private thing kept here: its text is never logged and never put in a
// notice. It leaves only as the answer to a tool the owner's question called.
import { randomUUID } from 'node:crypto'
import { RO, WRITES, fail, instant, isDay, offsetOf, say, tool } from './meds.js'
import { DAY, MIN, localDay } from './sleep.js'

const plain = (s) => String(s).normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()
const monday = (ms, tz) => {
  const day = Date.parse(localDay(ms, tz))
  return localDay(day - ((new Date(day).getUTCDay() + 6) % 7) * DAY)
}
const mean = (list) => Number((list.reduce((a, b) => a + b, 0) / list.length).toFixed(1))

export function createJournal({ storage, settings, clock, offset = offsetOf }) {
  const entries = () => storage.select('journal')

  const tools = [
    tool(
      'journal_write',
      'Keep a journal entry in the owner’s own words, with their mood from 1 (bad) to 5 (great) if they gave one.',
      { text: { type: 'string', minLength: 1, maxLength: 20000 }, mood: { type: 'integer', minimum: 1, maximum: 5 } },
      ['text'],
      WRITES,
      async ({ text, mood }) => {
        if (!String(text ?? '').trim()) return fail('There is nothing to write down.')
        if (mood !== undefined && mood !== null && !(Number.isInteger(mood) && mood >= 1 && mood <= 5)) return fail('Mood is 1 to 5.')
        const id = randomUUID()
        await storage.insert('journal', { id, at: clock(), ...(mood && { mood }), text, tags_json: '[]' })
        return say('Written down.', { id })
      },
    ),
    tool(
      'journal_read',
      'Read journal entries back, newest first, by day or by words. Only when the owner asks.',
      {
        day: { type: 'string', description: 'YYYY-MM-DD' },
        words: { type: 'string' },
        limit: { type: 'integer', minimum: 1, maximum: 20 },
      },
      [],
      RO,
      async (args) => {
        const tz = offset(clock())
        const words = plain(args?.words ?? '').split(/\s+/).filter(Boolean)
        const limit = Math.min(20, Math.max(1, Math.trunc(args?.limit ?? 10)))
        const found = (await entries())
          .filter((e) => !args?.day || localDay(e.at, tz) === args.day)
          .filter((e) => words.every((w) => plain(e.text).includes(w)))
          .sort((a, b) => b.at - a.at)
          .slice(0, limit)
        const lines = found.map((e) => `- ${localDay(e.at, tz)}${e.mood ? ` (mood ${e.mood})` : ''} [${e.id}]: ${e.text}`)
        return say(lines.join('\n') || 'No entries found.', { entries: found })
      },
    ),
    tool(
      'journal_mood',
      'The owner’s average mood, and a line per week.',
      { days: { type: 'integer', minimum: 1, maximum: 365 } },
      [],
      RO,
      async (args) => {
        const now = clock()
        const tz = offset(now)
        const days = args?.days ?? 30
        const rated = (await entries()).filter((e) => e.mood && e.at > now - days * DAY).sort((a, b) => a.at - b.at)
        if (rated.length === 0) return say('No mood written down for those days.', { average: null, weeks: [] })
        const byWeek = new Map()
        for (const e of rated) {
          const week = monday(e.at, tz)
          byWeek.set(week, [...(byWeek.get(week) ?? []), e.mood])
        }
        const weeks = [...byWeek].map(([week, moods]) => ({ week, average: mean(moods), entries: moods.length }))
        const average = mean(rated.map((e) => e.mood))
        const lines = weeks.map((w) => `Week of ${w.week}: ${w.average} (${w.entries})`)
        return say([`Average mood over ${days} days: ${average}.`, ...lines].join('\n'), { average, weeks })
      },
    ),
    tool(
      'journal_forget',
      'Delete one journal entry by id, or every entry before a day. Only when the owner asks.',
      { id: { type: 'string' }, before: { type: 'string', description: 'YYYY-MM-DD' } },
      [],
      { readOnlyHint: false, destructiveHint: true, openWorldHint: false },
      async (args) => {
        const { id, before } = args ?? {}
        if ((id === undefined) === (before === undefined)) return fail('Give either an id or a day.')
        // A day that cannot be read must never delete anything.
        if (before !== undefined && !isDay(before)) return fail('Give the day as YYYY-MM-DD.')
        const where = id === undefined ? { at: { lt: instant(before, '00:00', offset(clock())) } } : { id }
        const deleted = await storage.delete('journal', where)
        return say(`Forgotten: ${deleted} entries.`, { deleted })
      },
    ),
  ]

  return {
    tools: () => tools,

    async notices(now, tz = offset(now)) {
      const { journal_prompt: prompt, journal_hour: hour } = await settings()
      if (prompt !== 'evening' || new Date(now + tz * MIN).getUTCHours() < (Number(hour) || 21)) return []
      const date = localDay(now, tz)
      if ((await entries()).some((e) => localDay(e.at, tz) === date)) return []
      return [
        {
          key: `life-log:journal:${date}`,
          text: "How was today? Tell me and I'll write it down.",
          why: 'You switched on the evening journal question.',
          urgency: 'low',
        },
      ]
    },

    done: (key) => ({ closed: key.startsWith('life-log:journal:') }),
    brief: () => null,
  }
}
