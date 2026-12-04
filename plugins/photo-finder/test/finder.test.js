// SPDX-License-Identifier: AGPL-3.0-only
import { assert, memoryStorage, test } from './harness.js'
import { createFinder } from '../finder.js'

const DAY = 86_400_000
const NOW = Date.UTC(2026, 5, 15, 12, 0, 0)

const rows = () => [
  { id: 'A/1', takenAt: NOW - 3 * DAY, labels: ['office', 'wall'], text: 'Whiteboard: launch plan', kind: 'photo' },
  { id: 'B2', takenAt: NOW - 2 * DAY, labels: ['dog', 'park'], kind: 'photo' },
  { id: 'C3', takenAt: NOW - 1 * DAY, labels: ['screen'], text: 'Settings', kind: 'screenshot' },
]

test('search finds the whiteboard row first, with its alexia://photo/ url', async () => {
  const finder = createFinder({ storage: memoryStorage() })
  assert.deepEqual(await finder.index(rows()), { added: 3, updated: 0 })
  const { items, note } = await finder.search({ query: 'whiteboard from last week', from: NOW - 7 * DAY, to: NOW })
  assert.equal(note, undefined)
  assert.equal(items.length, 1)
  assert.equal(items[0].id, 'A/1')
  assert.equal(items[0].url, 'alexia://photo/A%2F1')
  assert.deepEqual(items[0].labels, ['office', 'wall'])
  assert.equal(items[0].text, 'Whiteboard: launch plan')
})

test('a label matches too, and the date filter drops photos outside it', async () => {
  const finder = createFinder({ storage: memoryStorage() })
  await finder.index(rows())
  assert.deepEqual((await finder.search({ query: 'dog' })).items.map((i) => i.id), ['B2'])
  assert.deepEqual((await finder.search({ query: 'dog', from: NOW - 1 * DAY })).items, [])
  assert.deepEqual((await finder.search({ query: 'dog', to: NOW - 5 * DAY })).items, [])
})

test('more words found scores higher, then newest first', async () => {
  const finder = createFinder({ storage: memoryStorage() })
  await finder.index([
    { id: 'old', takenAt: 1000, labels: ['dog', 'beach'], kind: 'photo' },
    { id: 'new', takenAt: 3000, labels: ['dog'], kind: 'photo' },
    { id: 'mid', takenAt: 2000, labels: ['dog'], kind: 'photo' },
  ])
  assert.deepEqual((await finder.search({ query: 'dog beach' })).items.map((i) => i.id), ['old', 'new', 'mid'])
})

test('the same id indexed again is an update', async () => {
  const storage = memoryStorage()
  const finder = createFinder({ storage })
  await finder.index(rows())
  assert.deepEqual(await finder.index([{ ...rows()[1], labels: ['cat'] }]), { added: 0, updated: 1 })
  assert.equal(await storage.count('photos'), 3)
  assert.deepEqual((await finder.search({ query: 'cat' })).items.map((i) => i.id), ['B2'])
  assert.deepEqual((await finder.search({ query: 'dog' })).items, [])
})

test('a query of only stop words gives nothing and a sentence', async () => {
  const finder = createFinder({ storage: memoryStorage() })
  await finder.index(rows())
  const { items, note } = await finder.search({ query: 'the photo of my' })
  assert.deepEqual(items, [])
  assert.ok(typeof note === 'string' && note.length > 0)
})

test('bad rows and oversize batches are refused without echoing what is in them', async () => {
  const finder = createFinder({ storage: memoryStorage() })
  await assert.rejects(finder.index([{ ...rows()[0], kind: 'secret-kind' }]), (e) => !e.message.includes('secret-kind') && /not in the expected form/.test(e.message))
  await assert.rejects(finder.index([{ ...rows()[0], text: 'x'.repeat(501) }]), /not in the expected form/)
  await assert.rejects(finder.index(Array.from({ length: 201 }, (_, n) => ({ ...rows()[0], id: String(n) }))), /too many/)
})
