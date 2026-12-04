// SPDX-License-Identifier: AGPL-3.0-only
import { assert, memoryStorage, test } from './harness.js'
import { createPlaces } from '../places.js'

const DAY = 86_400_000
const NOW = Date.UTC(2026, 5, 15, 12, 0, 0)
const pt = (at, kind = 'point') => ({ at, lat: 50.087, lon: 14.421, accuracy: 10, kind })

function setup() {
  const storage = memoryStorage()
  return { storage, places: createPlaces({ storage, now: () => NOW }) }
}

test('record keeps 3 new points, and the same 3 again are skipped', async () => {
  const { places } = setup()
  const items = [pt(NOW - 3000), pt(NOW - 2000), pt(NOW - 1000)]
  assert.deepEqual(await places.record(items), { added: 3, skipped: 0 })
  assert.deepEqual(await places.record(items), { added: 0, skipped: 3 })
})

test('the same time with another kind is a different place', async () => {
  const { places } = setup()
  assert.deepEqual(await places.record([pt(NOW - 1000, 'point'), pt(NOW - 1000, 'arrive')]), { added: 2, skipped: 0 })
})

test('history returns the points oldest first', async () => {
  const { places } = setup()
  await places.record([pt(NOW - 1000), pt(NOW - 3000), pt(NOW - 2000)])
  const { points, visits } = await places.history({ from: NOW - DAY, to: NOW })
  assert.deepEqual(
    points.map((p) => p.at),
    [NOW - 3000, NOW - 2000, NOW - 1000],
  )
  assert.equal(visits.length, 0)
  assert.deepEqual(Object.keys(points[0]).sort(), ['accuracy', 'at', 'lat', 'lon'])
})

test('an arrive and the next leave make one visit with from and to; an open one has no to', async () => {
  const { places } = setup()
  await places.record([pt(NOW - 5000, 'arrive'), pt(NOW - 4000, 'leave'), pt(NOW - 2000, 'arrive')])
  const { visits } = await places.history({ from: NOW - DAY, to: NOW })
  assert.deepEqual(visits, [
    { from: NOW - 5000, to: NOW - 4000, lat: 50.087, lon: 14.421 },
    { from: NOW - 2000, lat: 50.087, lon: 14.421 },
  ])
})

test('prune(30) drops a 40-day-old point and keeps a recent one', async () => {
  const { places, storage } = setup()
  await places.record([pt(NOW - 40 * DAY), pt(NOW - 1000)])
  assert.equal(await places.prune(30), 1)
  assert.equal(await storage.count('points'), 1)
  assert.equal(await places.prune(0), 0)
})

test('record prunes by the setting, at most once an hour', async () => {
  const storage = memoryStorage()
  let clock = NOW
  const places = createPlaces({ storage, now: () => clock })
  await storage.insert('points', { id: 'old', at: NOW - 40 * DAY, lat: 1, lon: 1, accuracy: 1, kind: 'point' })
  await places.record([pt(NOW - 1000)], '30')
  assert.equal(await storage.count('points'), 1)
  await storage.insert('points', { id: 'old2', at: NOW - 41 * DAY, lat: 1, lon: 1, accuracy: 1, kind: 'point' })
  clock += 60_000
  await places.record([pt(NOW - 500)], '30')
  assert.equal(await storage.count('points'), 3, 'no second prune inside the hour')
  clock += 2 * 3_600_000
  await places.record([pt(NOW - 400)], '30')
  assert.equal(await storage.count('points'), 3, 'pruned again after the hour: old2 gone, one added')
})

test('a range over 31 days is refused with a sentence', async () => {
  const { places } = setup()
  await assert.rejects(places.history({ from: NOW - 32 * DAY, to: NOW }), /31 days or less/)
})

test('bad items and oversize batches are refused without echoing coordinates', async () => {
  const { places } = setup()
  await assert.rejects(places.record([{ ...pt(NOW), lat: 123.456 }]), (error) => !error.message.includes('123.456') && /not in the expected form/.test(error.message))
  await assert.rejects(places.record(Array.from({ length: 501 }, (_, n) => pt(NOW - n))), /too many/)
})
