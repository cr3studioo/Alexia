// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { createSpeakerId } from '../speaker.js'

const quiet = { info() {}, warn() {}, error() {} }
const SEC = 16000

/** A table that keeps rows in an array the test can hand to a second instance ("restart"). */
function fakeStorage(rows = []) {
  const matches = (row, where) => Object.entries(where).every(([k, v]) => row[k] === v)
  return {
    rows,
    async select(_table, { where = {} } = {}) {
      return rows.filter((row) => matches(row, where))
    },
    async insert(_table, row) {
      rows.push(row)
      return rows.length
    },
    async delete(_table, where) {
      const keep = rows.filter((row) => !matches(row, where))
      const gone = rows.length - keep.length
      rows.splice(0, rows.length, ...keep)
      return gone
    },
  }
}

// The extractor seam: a segment filled with sample value n "sounds like" VECTORS[n].
// Against the print [1, 0, 0]: 1 -> cosine 1, 2 -> 0, 3 -> 0.5, 4 -> about 0.99.
const VECTORS = { 1: [1, 0, 0], 2: [0, 1, 0], 3: [0.5, 0.866, 0], 4: [0.9, 0.1, 0] }
const extract = (samples) => VECTORS[Math.round(samples[0] * 32768)]
const clip = (voice, seconds) => new Int16Array(Math.round(seconds * SEC)).fill(voice)

function make(options = {}) {
  const storage = options.storage ?? fakeStorage()
  const id = createSpeakerId({ paths: {}, storage, log: quiet, extract, ...options })
  return { id, storage }
}

function enrol(id) {
  id.startEnrolment()
  expect(id.offer(clip(1, 3))).toBe('kept 1/3')
  expect(id.offer(clip(1, 3))).toBe('kept 2/3')
  expect(id.offer(clip(1, 3))).toBe('enrolled')
}

test('unknown_without_print', async () => {
  const { id } = make()
  expect(id.enrolled()).toBe(false)
  expect(await id.who(clip(1, 3))).toBe('unknown')
})

test('three_offers_enrol', async () => {
  const { id, storage } = make({ now: () => 1234 })
  expect(id.offer(clip(1, 3))).toBeNull() // not enrolling yet
  enrol(id)
  expect(id.enrolled()).toBe(true)
  expect(await id.who(clip(1, 3))).toBe('owner') // also waits for the save
  expect(storage.rows).toEqual([{ id: 'owner', embedding: [1, 0, 0], at: 1234 }])
})

test('short_offers_skipped', () => {
  const { id } = make()
  id.startEnrolment()
  expect(id.offer(clip(1, 1.5))).toBeNull()
  expect(id.offer(clip(1, 1.9))).toBeNull()
  expect(id.offer(clip(1, 3))).toBe('kept 1/3')
  expect(id.enrolled()).toBe(false)
})

test('enrolment_times_out', () => {
  let clock = 1_000_000
  const { id } = make({ now: () => clock })
  id.startEnrolment()
  expect(id.offer(clip(1, 3))).toBe('kept 1/3')
  clock += 5 * 60_000 + 1
  expect(id.offer(clip(1, 3))).toBeNull()
  expect(id.offer(clip(1, 3))).toBeNull()
  expect(id.enrolled()).toBe(false)
})

test('owner_other_unknown_by_similarity', async () => {
  const { id } = make()
  enrol(id)
  expect(await id.who(clip(1, 2))).toBe('owner')
  expect(await id.who(clip(4, 2))).toBe('owner')
  expect(await id.who(clip(2, 2))).toBe('other')
  expect(await id.who(clip(3, 2))).toBe('unknown')
  expect(await id.who(clip(1, 0.5))).toBe('unknown') // under 1 s
})

test('forget_removes_print', async () => {
  const { id, storage } = make()
  enrol(id)
  id.forget()
  expect(id.enrolled()).toBe(false)
  expect(await id.who(clip(1, 3))).toBe('unknown') // waits for the delete
  expect(storage.rows).toEqual([])
})

test('print_survives_restart', async () => {
  const first = make()
  enrol(first.id)
  await first.id.who(clip(1, 3)) // lets the save finish
  const second = make({ storage: first.storage })
  expect(await second.id.who(clip(1, 3))).toBe('owner')
  expect(second.id.enrolled()).toBe(true)
  expect(await second.id.who(clip(2, 3))).toBe('other')
})
