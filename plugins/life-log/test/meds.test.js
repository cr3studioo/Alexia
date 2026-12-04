// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { createMeds } from '../meds.js'

const MIN = 60_000
const HOUR = 60 * MIN
const at = (time) => Date.parse(`2026-03-10T${time}:00Z`)

/** The host's storage calls these tools make, in memory. */
function memory() {
  const tables = {}
  const of = (t) => (tables[t] ??= [])
  return {
    tables,
    insert: async (t, row) => of(t).push({ ...row }),
    select: async (t) => of(t).map((r) => ({ ...r })),
    update: async (t, set, where) => of(t).filter((r) => r.id === where.id).forEach((r) => Object.assign(r, set)),
  }
}

function setup() {
  const storage = memory()
  const time = { now: at('07:00') }
  const meds = createMeds({ storage, settings: async () => ({ med_repeat_min: 30 }), clock: () => time.now, offset: () => 0 })
  const call = (name, args = {}) => meds.tools().find((t) => t.name === name).handler(args)
  const text = async (name, args) => (await call(name, args)).content[0].text
  const keys = async (now) => (await meds.notices(now, 0)).map((n) => n.key)
  return { storage, time, meds, call, text, keys }
}

const vitamin = { name: 'vitamin D', dose: '1 tablet', times: ['08:00'] }

test('times_make_due_notices', async () => {
  const { meds, text, keys } = setup()
  expect(await text('med_add', vitamin)).toContain("I'll remind you; I can't check what you took.")
  expect(await keys(at('07:59'))).toEqual([])
  const [notice] = await meds.notices(at('08:00'), 0)
  expect(notice).toMatchObject({ text: 'vitamin D 1 tablet — taken?', urgency: 'high' })
  expect(notice.key).toMatch(new RegExp(`^life-log:med:[^:]+:${at('08:00')}$`))
})

test('done_records_dose', async () => {
  const { storage, time, meds, call, keys } = setup()
  await call('med_add', vitamin)
  time.now = at('08:05')
  const [key] = await keys(time.now)
  expect(await meds.done(key)).toEqual({ closed: true })
  await meds.done(`${key}:again`)
  expect(storage.tables.med_doses).toHaveLength(1)
  expect(storage.tables.med_doses[0]).toMatchObject({ due_at: at('08:00'), taken_at: at('08:05') })
  expect(await keys(at('09:00'))).toEqual([])
})

test('repeat_once_then_silent', async () => {
  const { call, keys } = setup()
  await call('med_add', vitamin)
  const [first] = await keys(at('08:00'))
  expect(await keys(at('08:29'))).toEqual([first])
  expect(await keys(at('08:30'))).toEqual([`${first}:again`])
  // Still the same second key hours later, never a third one.
  expect(await keys(at('12:00'))).toEqual([`${first}:again`])
  expect(await keys(at('20:00'))).toEqual([])
})

test('limit_asks_before_recording', async () => {
  const { storage, time, call, text } = setup()
  await call('med_add', { name: 'ibuprofen', dose: '400 mg', every_h: 8, max_per_day: 1 })
  time.now = at('09:00')
  await call('med_taken', { name: 'Ibuprofen' })
  time.now = at('12:00')
  expect(await text('med_taken', { name: 'ibuprofen' })).toBe('That would be 2 today, over your limit of 1. Taken anyway?')
  expect(storage.tables.med_doses).toHaveLength(1)
  await call('med_taken', { name: 'ibuprofen', confirm: true })
  expect(storage.tables.med_doses).toHaveLength(2)
})

test('every_8h_from_first_dose', async () => {
  const { time, call, keys } = setup()
  await call('med_add', { name: 'ibuprofen', dose: '400 mg', every_h: 8 })
  expect(await keys(at('20:00'))).toEqual([])
  time.now = at('09:00')
  await call('med_taken', { name: 'ibuprofen' })
  expect(await keys(at('16:59'))).toEqual([])
  expect((await keys(at('17:00')))[0]).toMatch(new RegExp(`:${at('09:00') + 8 * HOUR}$`))
})

test('stopped_med_no_notices', async () => {
  const { call, keys } = setup()
  await call('med_add', vitamin)
  expect(await keys(at('08:00'))).toHaveLength(1)
  await call('med_stop', { name: 'vitamin d' })
  expect(await keys(at('08:00'))).toEqual([])
})
