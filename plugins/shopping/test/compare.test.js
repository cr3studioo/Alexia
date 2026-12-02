// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { buildPrompt, compare, parseTable } from '../compare.js'

const research = 'R1 is quiet [S1](https://reviews.example/r1) but misses corners.'
const reply = '```json\n' + JSON.stringify({
  table: [
    { name: 'R1', price: '7 990 CZK', pros: ['quiet'], cons: ['misses corners'], sources: ['https://reviews.example/r1', 'https://made-up.example/'] },
    { name: 'Unsourced', pros: [], cons: [], sources: ['https://made-up.example/'] },
  ],
}) + '\n```'
const row = { name: 'R1', price: '7 990 CZK', pros: ['quiet'], cons: ['misses corners'], sources: ['https://reviews.example/r1'] }

test('table_parsed_with_sources', async () => {
  expect(parseTable(reply, research)).toEqual([row])
  expect(parseTable('not a table')).toEqual([])
  expect(buildPrompt('robot vacuum', research, { budget: '8000 CZK' })).toContain('Budget: 8000 CZK')

  const calls = []
  const result = await compare(
    {
      capability: async (cap, args) => {
        calls.push([cap, args])
        return { content: [{ type: 'text', text: research }] }
      },
      sample: async () => reply,
    },
    { need: 'robot vacuum', candidates: ['R1'] },
  )
  expect(result.structuredContent.table).toEqual([row])
  expect(calls).toHaveLength(1)
  expect(calls[0][0]).toBe('web.research')
  expect(calls[0][1].query).toContain('R1')
})

test('no_web_research_says_so', async () => {
  const result = await compare(
    {
      capability: async () => Promise.reject(Object.assign(new Error('not available'), { code: -32050 })),
      sample: async () => {
        throw new Error('must not sample')
      },
    },
    { need: 'robot vacuum' },
  )
  expect(result).toEqual({ isError: true, content: [{ type: 'text', text: "I can't read reviews from here." }] })
})
