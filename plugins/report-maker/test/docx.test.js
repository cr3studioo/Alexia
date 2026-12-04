// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { test } from 'vitest'
import { unzip } from '../../documents/zip.js'
import { loadImages, stem, toDocx, writeNew } from '../docx.js'
import { parse } from '../markdown.js'

const PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==',
  'base64',
)

async function inFolder(run) {
  const made = realpathSync(mkdtempSync(join(tmpdir(), 'alexia-report-')))
  try {
    await run(made)
  } finally {
    rmSync(made, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 })
  }
}

const documentXml = (bytes) => unzip(bytes).get('word/document.xml').toString('utf8')

test('docx_is_a_zip_with_document_xml', async () => {
  const bytes = await toDocx(parse('text\n\n| a |\n|---|\n| b |\n\n1. c'), { title: 'T' })
  assert.equal(bytes.subarray(0, 2).toString('latin1'), 'PK')
  assert.match(documentXml(bytes), /<w:tblHeader/)
})

test('title_and_headings_present', async () => {
  const xml = documentXml(await toDocx(parse('# Findings\n\n## Sources'), { title: 'Žluťoučký report' }))
  for (const text of ['Žluťoučký report', 'Findings', 'Sources', 'Heading1', 'Heading2', 'TOC']) {
    assert.ok(xml.includes(text), text)
  }
})

test('image_outside_roots_becomes_alt_text', () =>
  inFolder(async (made) => {
    const opened = join(made, 'opened')
    mkdirSync(opened)
    const kept = join(opened, 'in.png')
    const outside = join(made, 'out.png')
    writeFileSync(kept, PNG)
    writeFileSync(outside, PNG)
    const slashed = (path) => path.replace(/\\/g, '/')
    const blocks = parse(`![kept](<${slashed(kept)}>)\n\n![secret chart](<${slashed(outside)}>)`)
    const images = await loadImages(blocks, [{ uri: pathToFileURL(opened).href }])
    assert.deepEqual([...images.keys()], [blocks[0].path])
    const bytes = await toDocx(blocks, { title: 'T', images })
    assert.ok(documentXml(bytes).includes('secret chart'))
    assert.equal([...unzip(bytes).keys()].filter((name) => /^word\/media\/./.test(name)).length, 1)
  }))

test('never_overwrites', () =>
  inFolder(async (made) => {
    const name = stem('Q3: results?')
    const first = await writeNew(made, name, 'docx', Buffer.from('one'))
    const second = await writeNew(made, name, 'docx', Buffer.from('two'))
    assert.equal(first.name, 'Q3 results.docx')
    assert.equal(second.name, 'Q3 results (2).docx')
    assert.equal(readFileSync(first.path, 'utf8'), 'one')
  }))
