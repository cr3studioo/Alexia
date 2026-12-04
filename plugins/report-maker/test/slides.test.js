// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict'
import { test } from 'vitest'
import { unzip, within } from '../../documents/zip.js'
import { parse, slides } from '../markdown.js'
import { toPdf } from '../pdf.js'
import { toPptx } from '../slides.js'

const deck = async (markdown, title) => {
  const files = unzip(await toPptx(slides(parse(markdown)), { title }))
  return within(files, /^ppt\/slides\/slide\d+\.xml$/).map((one) => one.bytes.toString('utf8'))
}

test('pptx_has_one_slide_per_heading', async () => {
  const made = await deck('# One\n\n- a **b**\n\n> Notes: n\n\n## Two\n\n| h |\n|---|\n| c |\n\n## Three', 'Deck')
  // The title slide, then one for each heading.
  assert.equal(made.length, 4)
})

test('title_slide_first', async () => {
  const [first, second] = await deck('# Chapter\n\n- a', 'The Whole Deck')
  assert.ok(first.includes('The Whole Deck'))
  assert.ok(second.includes('Chapter'))
})

test('pdf_starts_with_%PDF', async () => {
  const markdown =
    '# Příliš\n\nA [link](https://example.com) and **bold**.\n\n- a\n  - b\n\n| h |\n|---|\n| c |\n\n![gone](x.png)\n\n```\ncode\n```'
  const bytes = await toPdf(parse(markdown), { title: 'T' })
  assert.equal(bytes.subarray(0, 4).toString('latin1'), '%PDF')
})
