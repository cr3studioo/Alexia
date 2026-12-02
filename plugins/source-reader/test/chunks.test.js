// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { chunk, rank, stamp } from '../chunks.js'

test('overlap_kept', () => {
  const text = Array.from({ length: 400 }, (_, i) => `w${i}`).join(' ')
  const parts = chunk(text, { size: 300, overlap: 60 })
  expect(parts.length).toBeGreaterThan(3)
  for (let i = 1; i < parts.length; i += 1) {
    expect(parts[i - 1].text.split(' ')).toContain(parts[i].text.split(' ')[0])
    expect(parts[i].text.length).toBeLessThanOrEqual(300)
  }
  expect(parts.at(-1).text.endsWith('w399')).toBe(true)
})

test('stamps_kept', () => {
  const text = Array.from({ length: 60 }, (_, i) => `${stamp(i * 5)} line number ${i}`).join('\n')
  const parts = chunk(text, { size: 200, overlap: 50, keepStamps: true })
  expect(parts.length).toBeGreaterThan(3)
  for (const part of parts) {
    for (const line of part.text.split('\n')) expect(line).toMatch(/^\[\d\d:\d\d\] line number \d+$/)
  }
  expect(parts[0].t).toBe(0)
  expect(parts[1].t).toBeGreaterThan(0)
  expect(parts[0].text).toContain(parts[1].text.split('\n')[0])
})

test('rank_prefers_matching_chunk', () => {
  const parts = [{ text: 'the weather was fine' }, { text: 'Gradient descent trains the network' }, { text: 'Šli jsme k řece' }]
  expect(rank(parts, 'how does gradient descent work?')[0].text).toContain('Gradient')
  // Diacritics do not matter, and stop words alone match nothing.
  expect(rank(parts, 'rece')[0].text).toContain('řece')
  expect(rank(parts, 'what was the')[0].score).toBe(0)
})
