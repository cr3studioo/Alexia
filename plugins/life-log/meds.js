// SPDX-License-Identifier: AGPL-3.0-only
// Medication reminders: help, not a medical device. Columns appear with their first value, so
// rows are filtered here rather than by a column that may not exist yet.
import { randomUUID } from 'node:crypto'
import { fromJsonSchema } from '@alexia/sdk'
import { DAY, MIN, localDay } from './sleep.js'

const HOUR = 60 * MIN
const HONEST = "I'll remind you; I can't check what you took."
/** A dose is asked about for this long after it was due. */
const OPEN = 12 * HOUR
/** "Taken" this long before a time answers that time. */
const EARLY = HOUR

// shortcut: the PC's offset at one instant is used for the whole day, so a time next to a clock
// change can be an hour off.
export const offsetOf = (ms) => -new Date(ms).getTimezoneOffset()
export const say = (text, structuredContent) => ({ content: [{ type: 'text', text }], ...(structuredContent && { structuredContent }) })
export const fail = (text) => ({ isError: true, content: [{ type: 'text', text }] })
export const tool = (name, description, properties, required, annotations, handler) => ({
  name,
  config: { description, inputSchema: fromJsonSchema({ type: 'object', properties, required }), annotations },
  handler,
})
export const RO = { readOnlyHint: true, destructiveHint: false, openWorldHint: false }
export const WRITES = { readOnlyHint: false, destructiveHint: false, openWorldHint: false }
export const same = (a, b) => String(a).trim().toLowerCase() === String(b ?? '').trim().toLowerCase()

/** The instant of a local day (YYYY-MM-DD) and time. */
export const instant = (day, time, tz) => Date.parse(`${day}T${time}:00Z`) - tz * MIN

/** A real calendar day, YYYY-MM-DD. */
export const isDay = (day) => /^\d{4}-\d\d-\d\d$/.test(day) && !Number.isNaN(Date.parse(day)) && localDay(Date.parse(day)) === day

/** When something happened: nothing (now), "HH:MM", a day, or a date and time. Null if unreadable or ahead of now. */
export function parseAt(at, now, tz) {
  if (at === undefined || at === null || at === '') return now
  let ms
  if (/^([01]?\d|2[0-3]):[0-5]\d$/.test(at)) {
    ms = instant(localDay(now, tz), at.padStart(5, '0'), tz)
    // "At 23:00", said after midnight, was yesterday.
    if (ms > now + 5 * MIN) ms -= DAY
  } else if (isDay(at)) {
    ms = at === localDay(now, tz) ? now : instant(at, '12:00', tz)
  } else {
    ms = Date.parse(at)
  }
  return Number.isFinite(ms) && ms <= now + 5 * MIN ? ms : null
}

/** The latest due time at or before `until`, else null. `doses` are this medicine's. */
function slot(med, doses, until, tz) {
  if (med.every_h) {
    const last = Math.max(...doses.map((d) => d.taken_at).filter(Number.isFinite))
    const step = med.every_h * HOUR
    // Counted from the last dose taken, so there is nothing to ask before the first one.
    if (!Number.isFinite(last) || until < last + step) return null
    return last + Math.floor((until - last) / step) * step
  }
  const times = JSON.parse(med.times_json)
  const due = [until - DAY, until, until + DAY]
    .flatMap((ms) => times.map((t) => instant(localDay(ms, tz), t, tz)))
    .filter((ms) => ms <= until && ms >= med.created_at)
  return due.length > 0 ? Math.max(...due) : null
}

const answered = (doses, due) => doses.some((d) => d.due_at === due)
const takenOn = (doses, ms, tz) =>
  doses.filter((d) => !d.skipped && Number.isFinite(d.taken_at) && localDay(d.taken_at, tz) === localDay(ms, tz)).length
const when = (med) => (med.every_h ? `every ${med.every_h} h` : `at ${JSON.parse(med.times_json).join(', ')}`)
const line = (med) => `${med.name} ${med.dose}, ${when(med)}${med.max_per_day ? `, at most ${med.max_per_day} a day` : ''}`
const stamp = (ms, tz) => new Date(ms + tz * MIN).toISOString().slice(0, 16).replace('T', ' ')

export function createMeds({ storage, settings, clock, offset = offsetOf }) {
  const all = () => storage.select('meds')
  const active = async () => (await all()).filter((m) => m.active)
  const find = async (name) => (await active()).find((m) => same(m.name, name))
  const dosesOf = async (id) => (await storage.select('med_doses')).filter((d) => d.med_id === id)
  const keep = (med, due, takenAt) =>
    storage.insert('med_doses', { med_id: med.id, ...(due !== null && { due_at: due }), taken_at: takenAt, skipped: 0 })
  const unknown = (name) => fail(`I have no medicine called ${name}.`)
  const name = { type: 'string', minLength: 1, maxLength: 80 }

  const tools = [
    tool(
      'med_add',
      'Remind the owner to take a medicine, either at fixed local times or every few hours.',
      {
        name,
        dose: { type: 'string', maxLength: 80 },
        times: { type: 'array', minItems: 1, maxItems: 12, items: { type: 'string', description: 'HH:MM' } },
        every_h: { type: 'number', minimum: 1, maximum: 168 },
        max_per_day: { type: 'integer', minimum: 1, maximum: 48 },
      },
      ['name', 'dose'],
      WRITES,
      async (args) => {
        const { times, every_h: every, max_per_day: max } = args
        const called = String(args.name ?? '').trim()
        if (!called) return fail('Name the medicine.')
        if ((times === undefined) === (every === undefined)) return fail('Give either times or every_h.')
        if (times && !(times.length > 0 && times.every((t) => /^([01]\d|2[0-3]):[0-5]\d$/.test(t)))) return fail('Give times as HH:MM.')
        if (every !== undefined && !(every >= 1)) return fail('every_h must be at least 1.')
        if (await find(called)) return fail(`${called} is already on the list. Stop it first to change it.`)
        const first = (await all()).length === 0
        const med = {
          id: randomUUID(),
          name: called,
          dose: String(args.dose ?? '').trim(),
          ...(times ? { times_json: JSON.stringify([...new Set(times)].sort()) } : { every_h: every }),
          ...(max && { max_per_day: max }),
          active: 1,
          created_at: clock(),
        }
        await storage.insert('meds', med)
        const start = every ? ' Tell me when you take the first one and I will count from there.' : ''
        return say(`Added: ${line(med)}.${start}${first ? ` ${HONEST}` : ''}`)
      },
    ),
    tool('med_list', 'The medicines the owner is reminded about.', {}, [], RO, async () => {
      const meds = await active()
      return say(meds.map((m) => `- ${line(m)}`).join('\n') || 'No medicines on the list.', { meds })
    }),
    tool(
      'med_taken',
      'The owner says they took a medicine. Set confirm only after they agreed to go over the daily limit.',
      { name, at: { type: 'string', description: 'HH:MM or a date and time. Omit for now.' }, confirm: { type: 'boolean' } },
      ['name'],
      WRITES,
      async (args) => {
        const med = await find(args.name)
        if (!med) return unknown(args.name)
        const now = clock()
        const tz = offset(now)
        const at = parseAt(args.at, now, tz)
        if (at === null) return fail('I could not read that time, so nothing was written down.')
        const doses = await dosesOf(med.id)
        const count = takenOn(doses, at, tz) + 1
        if (med.max_per_day && count > med.max_per_day && args.confirm !== true) {
          return say(`That would be ${count} today, over your limit of ${med.max_per_day}. Taken anyway?`, { recorded: false })
        }
        let due = slot(med, doses, at + EARLY, tz)
        if (due !== null && (answered(doses, due) || at - due >= OPEN)) due = null
        await keep(med, due, at)
        return say(`Written down: ${med.name} ${med.dose}.`, { recorded: true })
      },
    ),
    tool('med_stop', 'Stop reminding about a medicine. Its history is kept.', { name }, ['name'], WRITES, async (args) => {
      const med = await find(args.name)
      if (!med) return unknown(args.name)
      await storage.update('meds', { active: 0 }, { id: med.id })
      return say(`No more reminders for ${med.name}.`)
    }),
    tool(
      'med_history',
      'When the owner took a medicine over the last days.',
      { name, days: { type: 'integer', minimum: 1, maximum: 365 } },
      ['name'],
      RO,
      async (args) => {
        // A stopped medicine keeps its history.
        const ids = (await all()).filter((m) => same(m.name, args.name)).map((m) => m.id)
        if (ids.length === 0) return unknown(args.name)
        const now = clock()
        const tz = offset(now)
        const since = now - (args.days ?? 7) * DAY
        const doses = (await storage.select('med_doses'))
          .filter((d) => ids.includes(d.med_id) && d.taken_at >= since)
          .sort((a, b) => a.taken_at - b.taken_at)
        return say(doses.map((d) => `- ${stamp(d.taken_at, tz)}`).join('\n') || 'Nothing written down for those days.', { doses })
      },
    ),
  ]

  return {
    tools: () => tools,

    async notices(now, tz = offset(now)) {
      const repeat = Number((await settings()).med_repeat_min) || 30
      const items = []
      for (const med of await active()) {
        const doses = await dosesOf(med.id)
        const due = slot(med, doses, now, tz)
        if (due === null || answered(doses, due) || now - due >= OPEN) continue
        if (med.max_per_day && takenOn(doses, now, tz) >= med.max_per_day) continue
        // The host says a high notice once per key, so two keys are at most two askings.
        const again = now - due >= repeat * MIN ? ':again' : ''
        items.push({
          key: `life-log:med:${med.id}:${due}${again}`,
          text: `${med.name} ${med.dose} — taken?`,
          why: `You asked me to remind you ${when(med)}.`,
          urgency: 'high',
        })
      }
      return items
    },

    async done(key) {
      const found = /^life-log:med:([^:]+):(\d+)(?::again)?$/.exec(key)
      const med = found && (await all()).find((m) => m.id === found[1])
      if (!med) return { closed: false }
      const due = Number(found[2])
      // Done on the first notice and again on the repeat is one dose.
      if (!answered(await dosesOf(med.id), due)) await keep(med, due, clock())
      return { closed: true }
    },

    brief: () => null,
  }
}
