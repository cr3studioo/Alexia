// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict'
import { test } from 'vitest'
import { parse, plain, slides } from '../markdown.js'

test('headings_lists_tables_parsed', () => {
  const blocks = parse(
    '# One\n\n#### Deep\n\nA **bold** *it* `co&de` [web](https://example.com) A &amp; B\n\n' +
      '- a\n  - b\n\ntext\n\n1. c\n\n| h1 | h2 |\n|----|----|\n| x | y |\n\n> quoted\n\n```\ncode\n```\n\nsee ![pic](a.png)',
  )
  assert.deepEqual(
    blocks.map((b) => b.type),
    ['heading', 'heading', 'paragraph', 'list', 'paragraph', 'list', 'table', 'quote', 'code', 'paragraph', 'image'],
  )
  assert.equal(blocks[1].level, 3)
  const runs = blocks[2].runs
  assert.equal(runs.find((r) => r.bold).text, 'bold')
  assert.equal(runs.find((r) => r.italic).text, 'it')
  assert.equal(runs.find((r) => r.code).text, 'co&de')
  assert.equal(runs.find((r) => r.link).link, 'https://example.com')
  assert.ok(plain(runs).endsWith('A & B'))
  assert.deepEqual(
    blocks[3].items.map((i) => [i.level, i.ordered, plain(i.runs)]),
    [[0, false, 'a'], [1, false, 'b']],
  )
  assert.equal(blocks[5].items[0].ordered, true)
  assert.deepEqual(blocks[6].header.map(plain), ['h1', 'h2'])
  assert.deepEqual(blocks[6].rows[0].map(plain), ['x', 'y'])
  assert.deepEqual(blocks[10], { type: 'image', path: 'a.png', alt: 'pic' })
})

test('slides_split_on_headings', () => {
  const deck = slides(parse('# A\n\n- one\n\n## B\n\ntext\n\n## C\n\n![p](p.png)'))
  assert.deepEqual(deck.map((s) => s.title), ['A', 'B', 'C'])
  assert.equal(deck[2].image.path, 'p.png')
  assert.equal(deck[2].bullets.length, 0)
})

test('more_than_six_bullets_spill', () => {
  const deck = slides(parse(`# Many\n\n${[1, 2, 3, 4, 5, 6, 7, 8].map((n) => `- ${String(n)}`).join('\n')}`))
  assert.deepEqual(deck.map((s) => [s.title, s.bullets.length]), [['Many', 6], ['Many', 2]])
})

test('notes_quote_becomes_notes', () => {
  const [slide, ...rest] = slides(parse('# A\n\n- x\n\n> Notes: say this'))
  assert.equal(rest.length, 0)
  assert.equal(slide.notes, 'say this')
  assert.equal(slide.bullets.length, 1)
})
