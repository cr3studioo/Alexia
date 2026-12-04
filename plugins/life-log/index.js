// SPDX-License-Identifier: AGPL-3.0-only
import { randomUUID } from 'node:crypto'
import { realpathSync } from 'node:fs'
import { pathToFileURL } from 'node:url'
import { fromJsonSchema, log, plugin } from '@alexia/sdk'
import { brief, notices, parseSaid, week } from './fitness.js'
import { createHabits } from './habits.js'
import { createJournal } from './journal.js'
import { createMeds } from './meds.js'
import { DAY, MIN, daysBetween, hm, localDay, nights } from './sleep.js'
import { createStore } from './store.js'

// The owner's body log. Health values are personal: nothing here logs them.
const alexia = plugin()
const store = createStore(alexia.storage)
const clock = () => Date.now()
const settings = () => alexia.settings()
const parts = [createMeds, createHabits, createJournal].map((create) => create({ storage: alexia.storage, settings, clock }))

const offset = (ms) => -new Date(ms).getTimezoneOffset()
const say = (text, structuredContent) => ({ content: [{ type: 'text', text }], ...(structuredContent && { structuredContent }) })
const fail = (text) => ({ isError: true, content: [{ type: 'text', text }] })
const num = (value, fallback) => (value !== undefined && value !== null && Number.isFinite(Number(value)) ? Number(value) : fallback)
const span = (days) => Math.min(30, Math.max(1, Math.trunc(num(days, 7))))
// Far enough back for the longest break worth naming.
const LOOKBACK = 60 * DAY

const RO = { readOnlyHint: true, destructiveHint: false, openWorldHint: false }
const WRITES = { readOnlyHint: false, destructiveHint: false, openWorldHint: false }
const schema = (properties = {}, required = []) => fromJsonSchema({ type: 'object', properties, required })
const daysProp = { days: { type: 'integer', minimum: 1, maximum: 30, description: 'How many days back. Defaults to 7.' } }
const clockProps = {
  now: { type: 'number', description: 'Now, in epoch milliseconds.' },
  tz_offset_min: { type: 'number', description: 'Minutes east of UTC.' },
}

alexia.tool(
  'record',
  {
    description: 'Keep health samples read from the owner’s phone.',
    inputSchema: schema({ items: { type: 'array', maxItems: 500, items: { type: 'object' } } }, ['items']),
    annotations: WRITES,
    _meta: { 'alexia/provides': ['health.record'], 'alexia/hub-only': true },
  },
  async ({ items }) => {
    if (!Array.isArray(items) || items.length > 500) return fail('Send at most 500 items.')
    const result = await store.record(items)
    return say(`Added ${result.added}, skipped ${result.skipped}.`, result)
  },
)

alexia.tool(
  'sleep',
  { description: 'How the owner slept: one line per night, from their own data. Not medical advice.', inputSchema: schema(daysProp), annotations: RO },
  async (args) => {
    const days = span(args?.days)
    const now = clock()
    const tz = offset(now)
    const today = localDay(now, tz)
    const list = nights(await store.since(now - (days + 1) * DAY), tz).filter((n) => daysBetween(n.date, today) < days)
    const lines = list.map((n) =>
      n.inBedMin
        ? `${n.date}: ${hm(n.inBedMin)} in bed (no sleep stages)`
        : `${n.date}: ${hm(n.asleepMin)} asleep, deep ${hm(n.deepMin)}, REM ${hm(n.remMin)}, awake ${hm(n.awakeMin)}`,
    )
    return say(lines.join('\n') || 'I have no sleep data for those days.', { nights: list })
  },
)

/** One said or phone workout, as a line the owner can read back. */
function workoutLine(r) {
  const parts = [r.activity ?? 'workout']
  if (r.end > r.start) parts.push(`${Math.round((r.end - r.start) / MIN)} min`)
  if (r.unit === 'km') parts.push(`${r.value} km`)
  if (r.detail) parts.push(`reps ${JSON.parse(r.detail).map((s) => (s.kg ? `${s.reps} at ${s.kg} kg` : s.reps)).join(', ')}`)
  return `- ${localDay(r.end, offset(r.end))}: ${parts.join(', ')}`
}

alexia.tool(
  'fitness',
  { description: 'How much the owner moved: workouts, minutes and steps over the last days.', inputSchema: schema(daysProp), annotations: RO },
  async (args) => {
    const days = span(args?.days)
    const now = clock()
    const rows = await store.since(now - days * DAY)
    const total = week(rows, now, days)
    const done = rows.filter((r) => r.kind === 'workout').sort((a, b) => a.end - b.end).map(workoutLine)
    const head = `Last ${days} days: ${total.workouts} workouts, ${total.minutes} min, ${total.steps} steps.`
    return say([head, ...done].join('\n'), total)
  },
)

alexia.tool(
  'log_workout',
  {
    description: 'Write down exercise the owner says they did, in their words (English or Czech), e.g. "ran 5 km in 28 min".',
    inputSchema: schema({ text: { type: 'string' } }, ['text']),
    annotations: WRITES,
  },
  async ({ text }) => {
    const got = parseSaid(text)
    if (!got) return fail('I could not tell which exercise that was, so nothing was written down.')
    const end = clock()
    const result = await store.record(
      [
        {
          id: `said:${randomUUID()}`,
          kind: 'workout',
          start: end - Math.min(got.durationMin ?? 0, 24 * 60) * MIN,
          end,
          activity: got.activity,
          ...(got.distanceKm && { value: got.distanceKm, unit: 'km' }),
          ...(got.sets?.length && { detail: JSON.stringify(got.sets) }),
        },
      ],
      'said',
    )
    if (result.added !== 1) return fail('I could not write that down.')
    const first = got.sets?.[0]
    const understood = [
      got.activity,
      got.distanceKm && `${got.distanceKm} km`,
      got.durationMin && `${got.durationMin} min`,
      first && `${got.sets.length}×${first.reps}${first.kg ? ` at ${first.kg} kg` : ''}`,
    ]
    return say(`Written down: ${understood.filter(Boolean).join(', ')}.`, got)
  },
)

alexia.tool(
  'forget_health',
  {
    description: 'Delete kept health data: everything, or only what ended before a day. Only when the owner asks.',
    inputSchema: schema({ before: { type: 'string', description: 'A day, YYYY-MM-DD. Omit to delete all of it.' } }),
    annotations: { readOnlyHint: false, destructiveHint: true, openWorldHint: false },
  },
  async (args) => {
    let before
    if (args?.before !== undefined) {
      // A day that cannot be read must never turn into "delete everything".
      const day = /^(\d{4})-(\d\d)-(\d\d)$/.exec(args.before)
      const at = day && new Date(Number(day[1]), Number(day[2]) - 1, Number(day[3]))
      if (!at || at.getDate() !== Number(day[3]) || at.getMonth() !== Number(day[2]) - 1) return fail('Give the day as YYYY-MM-DD.')
      before = at.getTime()
    }
    const deleted = await store.forget(before)
    return say(`Forgotten: ${deleted} entries.`, { deleted })
  },
)

alexia.tool(
  'notice_items',
  {
    description: 'Gentle observations worth a mention now. Takes `now` (epoch ms) and `tz_offset_min`.',
    inputSchema: schema(clockProps),
    annotations: RO,
    _meta: { 'alexia/provides': ['notice.items'] },
  },
  async (args) => {
    const now = num(args?.now, clock())
    const tz = num(args?.tz_offset_min, offset(now))
    const items = notices(await store.since(now - LOOKBACK), await settings(), now, tz)
    for (const part of parts) items.push(...(await part.notices(now, tz)))
    return say(items.map((i) => `- ${i.text}`).join('\n'), { items })
  },
)

alexia.tool(
  'notice_done',
  {
    description: 'The owner said the thing a notice was about is done. Takes the notice’s key.',
    inputSchema: schema({ key: { type: 'string' } }, ['key']),
    annotations: WRITES,
    _meta: { 'alexia/provides': ['notice.done'] },
  },
  async ({ key }) => {
    let closed = false
    if (String(key).startsWith('life-log:')) {
      for (const part of parts) closed ||= (await part.done?.(key))?.closed === true
    }
    return say(closed ? 'Closed.' : 'Nothing to close.', { closed })
  },
)

alexia.tool(
  'brief_section',
  {
    description: 'The life log’s section of a brief (`kind`: morning, evening or weekly).',
    inputSchema: schema({ kind: { type: 'string' }, ...clockProps }, ['kind']),
    annotations: RO,
    _meta: { 'alexia/provides': ['brief.section'] },
  },
  async (args) => {
    const now = num(args?.now, clock())
    const tz = num(args?.tz_offset_min, offset(now))
    const lines = [brief(await store.since(now - 9 * DAY), args?.kind, now, tz)]
    for (const part of parts) lines.push(await part.brief(args?.kind, now, tz))
    const text = lines.filter(Boolean).join('\n')
    return say(text, { title: 'Life log', text })
  },
)

for (const part of parts) for (const t of part.tools()) alexia.tool(t.name, t.config, t.handler)

if (isEntry()) {
  await alexia.start()
  log.info(`${alexia.manifest.name} is ready`)
}

/** True when run as the entry point; argv[1] is resolved through links first. */
function isEntry() {
  if (!process.argv[1]) return false
  try {
    return import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href
  } catch {
    return false
  }
}

export default alexia
