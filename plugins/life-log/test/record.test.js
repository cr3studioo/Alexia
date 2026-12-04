// SPDX-License-Identifier: AGPL-3.0-only
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { expect, test } from 'vitest'
import { createStore } from '../store.js'

/** The host's storage calls that `record` makes, in memory. */
function memory() {
  const rows = []
  return {
    rows,
    select: async (_table, { where }) => rows.filter((r) => where.id.in.includes(r.id)),
    insert: async (_table, row) => rows.push({ ...row }),
    update: async (_table, set, where) => rows.filter((r) => r.id === where.id).forEach((r) => Object.assign(r, set)),
  }
}

const steps = (end, value) => ({ id: 'steps:2026-03-02', kind: 'steps', start: 1000, end, value, unit: 'count' })

test('same_id_skipped', async () => {
  const storage = memory()
  const store = createStore(storage)
  expect(await store.record([steps(2000, 10), steps(2000, 10)])).toEqual({ added: 1, skipped: 1 })
  expect(await store.record([steps(2000, 10)])).toEqual({ added: 0, skipped: 1 })
  expect(storage.rows).toHaveLength(1)
})

test('newer_end_updates_steps_day', async () => {
  const storage = memory()
  const store = createStore(storage)
  await store.record([steps(2000, 10)])
  expect(await store.record([steps(3000, 25)])).toEqual({ added: 1, skipped: 0 })
  expect(await store.record([steps(2500, 15)])).toEqual({ added: 0, skipped: 1 })
  expect(storage.rows).toMatchObject([{ end: 3000, value: 25, source: 'phone' }])
})

test('late_steps_replace_same_end', async () => {
  const storage = memory()
  const store = createStore(storage)
  await store.record([steps(2000, 10)])
  expect(await store.record([steps(2000, 40)])).toEqual({ added: 1, skipped: 0 })
  expect(await store.record([{ ...steps(2000, 40), detail: 'watch' }])).toEqual({ added: 1, skipped: 0 })
  expect(storage.rows).toMatchObject([{ end: 2000, value: 40, detail: 'watch' }])
})

test('older_end_still_skipped', async () => {
  const storage = memory()
  const store = createStore(storage)
  await store.record([steps(3000, 25)])
  expect(await store.record([steps(2000, 99)])).toEqual({ added: 0, skipped: 1 })
  expect(storage.rows).toMatchObject([{ end: 3000, value: 25 }])
})

test('identical_row_skipped', async () => {
  const storage = memory()
  const store = createStore(storage)
  const row = { ...steps(2000, 10), detail: 'watch' }
  await store.record([row])
  expect(await store.record([row])).toEqual({ added: 0, skipped: 1 })
  expect(storage.rows).toHaveLength(1)
})

test('bad_kind_rejected', async () => {
  const storage = memory()
  const bad = [{ ...steps(2000, 1), kind: 'weight' }, steps(500, 1), null]
  expect(await createStore(storage).record(bad)).toEqual({ added: 0, skipped: 3 })
  expect(storage.rows).toEqual([])
})

test('record is bound to health.record and hidden from the model', async () => {
  process.env.ALEXIA_PLUGIN_DIR = join(dirname(fileURLToPath(import.meta.url)), '..')
  const { default: alexia } = await import('../index.js')
  const tool = alexia.server._registeredTools.record
  expect(tool._meta).toEqual({ 'alexia/provides': ['health.record'], 'alexia/hub-only': true })
  expect(tool.annotations).toMatchObject({ readOnlyHint: false, destructiveHint: false })
  expect(alexia.manifest.id).toBe('life-log')
})
