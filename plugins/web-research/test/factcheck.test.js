// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test, vi } from 'vitest'
import { DEADLINE_MS, extractClaims, factCheck, judge, lines } from '../factcheck.js'

const passage = 'The tower was completed in 1889 and stands in Paris.'
const found = { evidence: `[S1:P1]\n${passage}`, sources: [{ id: 'S1', url: 'https://example.org/', passages: [{ id: 'P1', text: passage }] }] }
const verdict = (value, text) => JSON.stringify({ verdict: value, quotes: [{ sourceId: 'S1', passageId: 'P1', text }] })
const claimList = (n) => Array.from({ length: n }, (_, i) => `${i + 1}. Checkable claim number ${i + 1}`).join('\n')

test('extracts_at_most_five_claims', async () => {
  const claims = await extractClaims(async () => claimList(9), 'text')
  expect(claims).toHaveLength(5)
  expect(claims[0]).toBe('Checkable claim number 1')
})

test('unverifiable_quote_dropped', async () => {
  const result = await judge(async () => verdict('supported', 'completed in 1925, they say'), 'claim', found)
  expect(result).toEqual({ verdict: 'unclear', sources: [] })
})

test('contradicted_claim_marked', async () => {
  const sample = async (system) => system.startsWith('List') ? 'The tower was completed in 1925' : verdict('contradicted', 'completed in 1889')
  const claims = await factCheck({ text: 'The tower was completed in 1925.', sample, research: async () => found })
  expect(claims).toEqual([{ claim: 'The tower was completed in 1925', verdict: 'contradicted', sources: [{ url: 'https://example.org/', quote: 'completed in 1889' }] }])
  expect(lines(claims)).toBe('✗ The tower was completed in 1925 — https://example.org/')
})

test('bounded_to_100_seconds', async () => {
  vi.useFakeTimers()
  try {
    let done = false
    const running = factCheck({ text: 'text', sample: async () => claimList(2), research: () => new Promise(() => {}) }).then((claims) => { done = true; return claims })
    await vi.advanceTimersByTimeAsync(99_999)
    expect(done).toBe(false)
    await vi.advanceTimersByTimeAsync(1)
    expect(DEADLINE_MS).toBe(100_000)
    expect((await running).map((c) => c.verdict)).toEqual(['unclear', 'unclear'])
  } finally {
    vi.useRealTimers()
  }
})

test('three_at_once', async () => {
  let running = 0
  let most = 0
  let calls = 0
  const research = async () => {
    calls++
    most = Math.max(most, ++running)
    await new Promise((resolve) => setTimeout(resolve, 10))
    running--
    return { evidence: '', sources: [] }
  }
  await factCheck({ text: 'text', sample: async () => claimList(5), research })
  expect(most).toBe(3)
  expect(calls).toBe(5)
})
