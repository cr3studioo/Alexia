// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { createJournal } from '../journal.js'

const at = (day, time = '12:00') => Date.parse(`${day}T${time}:00Z`)

/** The host's storage calls these tools make, in memory. */
function memory() {
  const tables = {}
  const of = (t) => (tables[t] ??= [])
  return {
    tables,
    insert: async (t, row) => of(t).push({ ...row }),
    select: async (t) => of(t).map((r) => ({ ...r })),
    delete: async (t, where) => {
      const before = of(t).length
      tables[t] = of(t).filter((r) => !(where.at ? r.at < where.at.lt : r.id === where.id))
      return before - tables[t].length
    },
  }
}

function setup(settings = {}) {
  const storage = memory()
  const time = { now: at('2026-03-10') }
  const journal = createJournal({ storage, settings: async () => settings, clock: () => time.now, offset: () => 0 })
  const call = (name, args = {}) => journal.tools().find((t) => t.name === name).handler(args)
  const write = (day, text, mood) => {
    time.now = at(day)
    return call('journal_write', { text, mood })
  }
  return { storage, journal, call, write }
}

test('entry_with_mood_kept', async () => {
  const { storage, write } = setup()
  await write('2026-03-10', 'A good walk', 4)
  expect((await write('2026-03-10', 'x', 9)).isError).toBe(true)
  expect(storage.tables.journal).toHaveLength(1)
  expect(storage.tables.journal[0]).toMatchObject({ text: 'A good walk', mood: 4, at: at('2026-03-10') })
})

test('read_by_day_and_words', async () => {
  const { call, write } = setup()
  await write('2026-03-09', 'Procházka v parku')
  await write('2026-03-10', 'Long meeting')
  const texts = async (args) => (await call('journal_read', args)).structuredContent.entries.map((e) => e.text)
  expect(await texts({ day: '2026-03-10' })).toEqual(['Long meeting'])
  expect(await texts({ words: 'prochazka PARKU' })).toEqual(['Procházka v parku'])
  expect(await texts({ limit: 1 })).toEqual(['Long meeting'])
})

test('mood_average_per_week', async () => {
  const { call, write } = setup()
  await write('2026-03-03', 'a', 2)
  await write('2026-03-09', 'b', 4)
  await write('2026-03-10', 'c', 5)
  expect((await call('journal_mood')).structuredContent).toEqual({
    average: 3.7,
    weeks: [
      { week: '2026-03-02', average: 2, entries: 1 },
      { week: '2026-03-09', average: 4.5, entries: 2 },
    ],
  })
})

test('evening_prompt_only_when_on', async () => {
  const evening = at('2026-03-10', '21:00')
  expect(await setup({ journal_prompt: 'off' }).journal.notices(evening, 0)).toEqual([])
  const { journal, write } = setup({ journal_prompt: 'evening', journal_hour: 21 })
  expect(await journal.notices(at('2026-03-10', '20:59'), 0)).toEqual([])
  expect(await journal.notices(evening, 0)).toMatchObject([{ key: 'life-log:journal:2026-03-10', urgency: 'low' }])
  await write('2026-03-10', 'done already')
  expect(await journal.notices(evening, 0)).toEqual([])
})

test('forget_before_date', async () => {
  const { storage, call, write } = setup()
  await write('2026-03-08', 'old')
  await write('2026-03-10', 'new')
  expect((await call('journal_forget', { before: '2026-02-30' })).isError).toBe(true)
  expect((await call('journal_forget')).isError).toBe(true)
  expect(storage.tables.journal).toHaveLength(2)
  await call('journal_forget', { before: '2026-03-10' })
  expect(storage.tables.journal.map((e) => e.text)).toEqual(['new'])
})
